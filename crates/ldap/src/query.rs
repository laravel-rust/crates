//! The query builder.

use std::fmt;
use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::pin::Pin;

use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use laravel::pagination::{self, Paginator};

use crate::connection::{self, Connection, Search, SearchScope};
use crate::dn;
use crate::entry::Entry;
use crate::error::Error;
use crate::filter::{Filter, all, attr};
use crate::model::Model;

/// How many entries the directory sends at a time, unless a query asks for another number.
/// Active Directory sends at most 1000 per page.
const PAGE_SIZE: u32 = 1000;

/// A search of the directory, built up step by step and run by [`get`](Query::get),
/// [`first`](Query::first) and the other methods that return a future.
///
/// Start one with [`laravel_ldap::query`](crate::query()), [`Connection::query`], or the
/// `query` of a [model](crate::Model), which only finds entries of the model's kind:
///
/// ```no_run
/// use laravel_ldap::openldap::User;
/// use laravel_ldap::{Model, attr};
///
/// # async fn example() -> Result<(), laravel_ldap::Error> {
/// let engineers = User::query()
///     .within("ou=People,{base}")
///     .filter(attr("departmentNumber").eq("Engineering"))
///     .filter(attr("mail").ends_with("@example.com") | attr("title").contains("Engineer"))
///     .order_by("sn")
///     .get()
///     .await?;
/// # Ok(())
/// # }
/// ```
///
/// Every value is escaped when the filter is written out, so values from a form or a request
/// can't change the shape of the search.
#[must_use = "a query does nothing until it is run, as with `.get().await`"]
pub struct Query<M = Entry> {
    connection: Target,
    base: Option<String>,
    scope: SearchScope,
    kind: Option<Filter>,
    filter: Option<Filter>,
    error: Option<Error>,
    selects: Vec<String>,
    required: Vec<String>,
    limit: Option<usize>,
    page_size: u32,
    order: Vec<(String, bool)>,
    model: PhantomData<fn() -> M>,
}

/// Which connection a query runs on.
#[derive(Clone)]
enum Target {
    Default,
    Named(String),
    Connection(Connection),
}

impl<M> Clone for Query<M> {
    fn clone(&self) -> Self {
        Self {
            connection: self.connection.clone(),
            base: self.base.clone(),
            scope: self.scope,
            kind: self.kind.clone(),
            filter: self.filter.clone(),
            error: self.error.clone(),
            selects: self.selects.clone(),
            required: self.required.clone(),
            limit: self.limit,
            page_size: self.page_size,
            order: self.order.clone(),
            model: PhantomData,
        }
    }
}

impl<M> fmt::Debug for Query<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Query")
            .field("base", &self.base)
            .field("scope", &self.scope)
            .field(
                "filter",
                &self.compose().ok().map(|filter| filter.to_string()),
            )
            .field("selects", &self.selects)
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

/// A query for any entry, on the default connection.
pub fn query() -> Query {
    Query::new(Target::Default)
}

impl Query<Entry> {
    pub(crate) fn on_connection(connection: Connection) -> Self {
        Self::new(Target::Connection(connection))
    }
}

impl<M> Query<M> {
    fn new(connection: Target) -> Self {
        Self {
            connection,
            base: None,
            scope: SearchScope::Subtree,
            kind: None,
            filter: None,
            error: None,
            selects: Vec::new(),
            required: Vec::new(),
            limit: None,
            page_size: PAGE_SIZE,
            order: Vec::new(),
            model: PhantomData,
        }
    }

    /// A query for entries of the model's kind.
    pub(crate) fn for_model() -> Self
    where
        M: Model,
    {
        let connection =
            M::connection().map_or(Target::Default, |name| Target::Named(name.to_owned()));
        let mut query = Self::new(connection);
        query.kind = Some(M::kind());
        query.required = vec![M::guid_key().to_owned()];
        query
    }

    /// The same query, for another model.
    pub(crate) fn cast<N>(self) -> Query<N> {
        Query {
            connection: self.connection,
            base: self.base,
            scope: self.scope,
            kind: self.kind,
            filter: self.filter,
            error: self.error,
            selects: self.selects,
            required: self.required,
            limit: self.limit,
            page_size: self.page_size,
            order: self.order,
            model: PhantomData,
        }
    }

    /// Run the query on the connection with this name.
    pub fn on(mut self, connection: impl Into<String>) -> Self {
        self.connection = Target::Named(connection.into());
        self
    }

    /// Search below this DN instead of the connection's base DN. `{base}` stands for the base
    /// DN, as in `ou=People,{base}`.
    pub fn within(mut self, base: impl Into<String>) -> Self {
        self.base = Some(base.into());
        self
    }

    /// Search only the entries right below the base, not deeper ones.
    pub fn list(mut self) -> Self {
        self.scope = SearchScope::OneLevel;
        self
    }

    /// Read only the base entry itself.
    pub fn read(mut self) -> Self {
        self.scope = SearchScope::Base;
        self
    }

    /// Search the base and everything below it, which queries do unless told otherwise.
    pub fn recursive(mut self) -> Self {
        self.scope = SearchScope::Subtree;
        self
    }

    /// Ask only for these attributes. Without a call to `select`, entries come with all their
    /// attributes, apart from operational ones such as `createTimestamp`, which must be named.
    pub fn select<S: Into<String>>(mut self, attributes: impl IntoIterator<Item = S>) -> Self {
        self.selects = attributes.into_iter().map(Into::into).collect();
        self
    }

    /// Ask for these attributes too.
    pub fn add_select<S: Into<String>>(mut self, attributes: impl IntoIterator<Item = S>) -> Self {
        if self.selects.is_empty() {
            self.selects.push("*".to_owned());
        }
        self.selects.extend(attributes.into_iter().map(Into::into));
        self
    }

    /// Only find entries the filter matches. Several calls must all match. `None` is skipped,
    /// which helps with optional search fields.
    ///
    /// ```
    /// use laravel_ldap::{attr, query};
    ///
    /// let department: Option<&str> = None;
    /// let query = query()
    ///     .filter(attr("objectClass").eq("person"))
    ///     .filter(department.map(|name| attr("departmentNumber").eq(name)));
    ///
    /// assert_eq!(query.to_filter()?.to_string(), "(objectClass=person)");
    /// # Ok::<(), laravel_ldap::Error>(())
    /// ```
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        if let Some(filter) = filter.into() {
            self.filter = Some(match self.filter.take() {
                Some(existing) => existing & filter,
                None => filter,
            });
        }
        self
    }

    /// Also find entries this filter matches: the filter so far, *or* this one.
    ///
    /// ```
    /// use laravel_ldap::{attr, query};
    ///
    /// let query = query()
    ///     .filter(attr("cn").eq("John Doe"))
    ///     .or_filter(attr("cn").eq("Jane Doe"));
    ///
    /// assert_eq!(query.to_filter()?.to_string(), "(|(cn=John Doe)(cn=Jane Doe))");
    /// # Ok::<(), laravel_ldap::Error>(())
    /// ```
    ///
    /// What a model requires always applies on top: a model's `or_filter` never finds entries
    /// of another kind.
    pub fn or_filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        if let Some(filter) = filter.into() {
            self.filter = Some(match self.filter.take() {
                Some(existing) => existing | filter,
                None => filter,
            });
        }
        self
    }

    /// Add a filter written as text, such as `(&(objectClass=user)(cn=J*))`. Its values are
    /// taken as they are written, so never put input from a user in it; use [`filter`](Self::filter)
    /// for that.
    ///
    /// A filter that doesn't parse makes the query fail with [`Error::InvalidFilter`] when it
    /// runs.
    pub fn raw_filter(self, filter: &str) -> Self {
        match Filter::parse(filter) {
            Ok(filter) => self.filter(filter),
            Err(error) => self.failing(error),
        }
    }

    /// Add a condition only when `condition` is true.
    ///
    /// ```
    /// use laravel_ldap::{attr, query};
    ///
    /// let only_active = true;
    /// let query = query().when(only_active, |query| query.filter(attr("employeeType").eq("active")));
    /// ```
    pub fn when(self, condition: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if condition { then(self) } else { self }
    }

    /// Find at most this many entries.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// How many entries the directory sends at a time. The default is 1000, which is also the
    /// most Active Directory sends.
    pub fn page_size(mut self, size: u32) -> Self {
        self.page_size = size.max(1);
        self
    }

    /// Sort the entries by the first value of this attribute, in any letter case. LDAP servers
    /// don't sort without an extension many of them lack, so the entries are sorted after they
    /// arrived: a sorted query reads every entry it matches, even with a limit.
    pub fn order_by(mut self, attribute: impl Into<String>) -> Self {
        self.order.push((attribute.into(), false));
        self
    }

    /// Sort the entries by this attribute, the largest first.
    pub fn order_by_desc(mut self, attribute: impl Into<String>) -> Self {
        self.order.push((attribute.into(), true));
        self
    }

    fn failing(mut self, error: Error) -> Self {
        self.error.get_or_insert(error);
        self
    }

    /// The filter the query sends: what the model requires, and the filters added to the
    /// query.
    ///
    /// # Errors
    ///
    /// Fails when a raw filter didn't parse, or an attribute name can't be written into a
    /// filter.
    pub fn to_filter(&self) -> Result<Filter, Error> {
        let filter = self.compose()?;
        filter.validate()?;
        Ok(filter)
    }

    fn compose(&self) -> Result<Filter, Error> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }

        let parts: Vec<Filter> = self.kind.iter().chain(&self.filter).cloned().collect();

        Ok(if parts.is_empty() {
            Filter::everything()
        } else {
            all(parts)
        })
    }

    fn connection(&self) -> Result<Connection, Error> {
        match &self.connection {
            Target::Default => connection::resolve(None),
            Target::Named(name) => connection::resolve(Some(name)),
            Target::Connection(connection) => Ok(connection.clone()),
        }
    }

    /// The attributes to ask for.
    fn attributes(&self) -> Vec<String> {
        let mut attributes = if self.selects.is_empty() {
            vec!["*".to_owned()]
        } else {
            self.selects.clone()
        };

        // `1.1` asks for no attributes at all.
        if attributes.iter().any(|name| name == "1.1") {
            return vec!["1.1".to_owned()];
        }
        if !self.selects.is_empty() && !attributes.iter().any(|name| name == "*") {
            attributes.push("objectClass".to_owned());
        }
        for name in self
            .order
            .iter()
            .map(|(name, _)| name)
            .chain(&self.required)
        {
            if !attributes
                .iter()
                .any(|selected| selected.eq_ignore_ascii_case(name))
            {
                attributes.push(name.clone());
            }
        }

        attributes
    }

    /// Run the search, handing each page of entries to `page` until it returns `false`.
    async fn each_page(&self, mut page: impl FnMut(Vec<Entry>) -> bool) -> Result<(), Error> {
        let connection = self.connection()?;
        let filter = self.to_filter()?.to_string();
        let base = dn::with_base(
            self.base.as_deref().unwrap_or(connection.base_dn()),
            connection.base_dn(),
        );
        let attributes = self.attributes();
        let name = Some(connection.name().to_owned());
        let entries = |raw: Vec<connection::RawEntry>| {
            raw.into_iter()
                .map(|entry| {
                    let mut entry = Entry::existing(entry.dn, entry.attributes, name.clone());
                    entry.also_select(&self.required);
                    entry
                })
                .collect::<Vec<_>>()
        };

        // A limit without sorting is the server's to keep, in one request.
        if let Some(limit) = self.limit.filter(|_| self.order.is_empty()) {
            if limit == 0 {
                return Ok(());
            }
            let found = connection
                .search(&Search {
                    base: &base,
                    scope: self.scope,
                    filter: &filter,
                    attributes: &attributes,
                    size_limit: Some(limit),
                    page_size: None,
                    cookie: Vec::new(),
                })
                .await?;
            let mut found = entries(found.entries);
            found.truncate(limit);
            page(found);
            return Ok(());
        }

        let mut cookie = Vec::new();
        loop {
            let found = connection
                .search(&Search {
                    base: &base,
                    scope: self.scope,
                    filter: &filter,
                    attributes: &attributes,
                    size_limit: None,
                    page_size: Some(self.page_size),
                    cookie,
                })
                .await?;
            let next = found.cookie;
            if !page(entries(found.entries)) {
                return Ok(());
            }
            match next {
                Some(next) => cookie = next,
                None => return Ok(()),
            }
        }
    }

    /// Sort entries as the query asks.
    fn sort(&self, entries: &mut [Entry]) {
        if self.order.is_empty() {
            return;
        }
        entries.sort_by(|left, right| {
            for (attribute, descending) in &self.order {
                let key = |entry: &Entry| entry.first(attribute).map(str::to_lowercase);
                let ordering = key(left).cmp(&key(right));
                let ordering = if *descending {
                    ordering.reverse()
                } else {
                    ordering
                };
                if ordering.is_ne() {
                    return ordering;
                }
            }
            std::cmp::Ordering::Equal
        });
    }

    /// Every entry the query finds.
    ///
    /// Large results are fetched in pages, so a query can find more entries than a server
    /// sends for one request.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be reached or refuses the search, or the filter isn't
    /// valid.
    pub async fn get(self) -> Result<Vec<M>, Error>
    where
        M: Model,
    {
        let mut entries = Vec::new();
        self.each_page(|page| {
            entries.extend(page);
            true
        })
        .await?;

        self.sort(&mut entries);
        if let Some(limit) = self.limit {
            entries.truncate(limit);
        }

        Ok(entries.into_iter().map(M::from_entry).collect())
    }

    /// The first entry the query finds, or `None`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn first(self) -> Result<Option<M>, Error>
    where
        M: Model,
    {
        Ok(self.limit(1).get().await?.into_iter().next())
    }

    /// The first entry the query finds, or [`Error::NotFound`], which answers a request with
    /// `404`.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotFound`] when there is none, and as [`get`](Self::get) does.
    pub async fn first_or_fail(self) -> Result<M, Error>
    where
        M: Model,
    {
        let description = self
            .to_filter()
            .map_or_else(|_| "the query".to_owned(), |filter| format!("`{filter}`"));

        self.first().await?.ok_or(Error::NotFound(description))
    }

    /// Whether the query finds anything.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn exists(self) -> Result<bool, Error> {
        let mut found = false;
        self.select(["1.1"])
            .limit(1)
            .each_page(|page| {
                found = !page.is_empty();
                false
            })
            .await?;
        Ok(found)
    }

    /// How many entries the query finds. The entries are read without their attributes to
    /// count them.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn count(self) -> Result<usize, Error> {
        let limit = self.limit;
        let mut count = 0;
        let mut query = self.select(["1.1"]);
        query.order.clear();
        query
            .each_page(|page| {
                count += page.len();
                true
            })
            .await?;
        Ok(limit.map_or(count, |limit| count.min(limit)))
    }

    /// The entry with this DN, if the query finds it. `{base}` stands for the base DN.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn find(self, dn: &str) -> Result<Option<M>, Error>
    where
        M: Model,
    {
        self.within(dn.to_owned()).read().first().await
    }

    /// The entry with this DN, or [`Error::NotFound`].
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotFound`] when there is none, and as [`get`](Self::get) does.
    pub async fn find_or_fail(self, dn: &str) -> Result<M, Error>
    where
        M: Model,
    {
        self.find(dn)
            .await?
            .ok_or_else(|| Error::NotFound(format!("`{dn}`")))
    }

    /// The first entry whose attribute has this value.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn find_by(self, attribute: &str, value: impl AsRef<[u8]>) -> Result<Option<M>, Error>
    where
        M: Model,
    {
        self.filter(attr(attribute).eq(value)).first().await
    }

    /// The first entry whose attribute has this value, or [`Error::NotFound`].
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotFound`] when there is none, and as [`get`](Self::get) does.
    pub async fn find_by_or_fail(self, attribute: &str, value: impl AsRef<[u8]>) -> Result<M, Error>
    where
        M: Model,
    {
        let shown = String::from_utf8_lossy(value.as_ref()).into_owned();
        self.find_by(attribute, value)
            .await?
            .ok_or_else(|| Error::NotFound(format!("`{attribute}={shown}`")))
    }

    /// The entry with this unique identifier: the value of the model's
    /// [`guid_key`](crate::Model::guid_key), such as an OpenLDAP `entryUUID` or an Active
    /// Directory `objectGUID`, written as a GUID.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn find_by_guid(self, guid: &str) -> Result<Option<M>, Error>
    where
        M: Model,
    {
        match M::guid_filter(guid) {
            Some(filter) => self.filter(filter).first().await,
            None => Ok(None),
        }
    }

    /// The results a page at a time, as a stream of pages of at most `size` entries. Use it to
    /// go through a large directory without holding all of it in memory.
    ///
    /// ```no_run
    /// use laravel::stream::TryStreamExt;
    /// use laravel_ldap::Model;
    /// use laravel_ldap::openldap::User;
    ///
    /// # async fn example() -> Result<(), laravel_ldap::Error> {
    /// let mut pages = User::query().where_equals("employeeType", "staff").chunk(500);
    ///
    /// while let Some(users) = pages.try_next().await? {
    ///     for user in users {
    ///         tracing::info!(dn = user.dn(), "checking");
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Each page is one request to the directory. A sorted or limited query reads every entry
    /// it matches before the first page, to sort them.
    pub fn chunk(self, size: u32) -> BoxStream<'static, Result<Vec<M>, Error>>
    where
        M: Model,
    {
        let size = size.max(1);
        let query = self.page_size(size);

        if !query.order.is_empty() || query.limit.is_some() {
            return Box::pin(stream::once(query.get()).flat_map(move |result| {
                let pages: Vec<Result<Vec<M>, Error>> = match result {
                    Ok(entries) => entries
                        .chunks(size as usize)
                        .map(|chunk| Ok(chunk.to_vec()))
                        .collect(),
                    Err(error) => vec![Err(error)],
                };
                stream::iter(pages)
            }));
        }

        let start = Pager::start(&query);
        Box::pin(stream::try_unfold(start, |pager| async move {
            match pager {
                Ok(Some(mut pager)) => pager.next().await,
                Ok(None) => Ok(None),
                Err(error) => Err(error),
            }
        }))
    }

    /// One page of the results, with the total, as Laravel's
    /// [`Paginator`](laravel::pagination::Paginator): the page that the request's `page`
    /// parameter asks for, or the one [`page`](PendingPage::page) names.
    ///
    /// ```no_run
    /// use laravel::pagination::Paginator;
    /// use laravel::prelude::*;
    /// use laravel_ldap::Model;
    /// use laravel_ldap::openldap::User;
    ///
    /// pub async fn index() -> laravel::Result<Json<Paginator<User>>> {
    ///     Ok(Json(User::query().order_by("cn").paginate(25).await?))
    /// }
    /// ```
    ///
    /// LDAP has no offsets, so the directory is read up to the end of the results to count
    /// them, while only the page's entries are kept.
    pub fn paginate(self, per_page: u64) -> PendingPage<M> {
        PendingPage {
            query: self,
            per_page: per_page.max(1),
            page: None,
        }
    }
}

/// Where a paged search is: its request, and the cookie of the next page.
struct Pager<M> {
    connection: Connection,
    base: String,
    scope: SearchScope,
    filter: String,
    attributes: Vec<String>,
    required: Vec<String>,
    page_size: u32,
    cookie: Vec<u8>,
    model: PhantomData<fn() -> M>,
}

impl<M: Model> Pager<M> {
    /// The pager of a query, or the error that stops it before the first page.
    fn start(query: &Query<M>) -> Result<Option<Self>, Error> {
        let connection = query.connection()?;
        let filter = query.to_filter()?.to_string();
        let base = dn::with_base(
            query.base.as_deref().unwrap_or(connection.base_dn()),
            connection.base_dn(),
        );

        Ok(Some(Self {
            base,
            scope: query.scope,
            filter,
            attributes: query.attributes(),
            required: query.required.clone(),
            page_size: query.page_size,
            cookie: Vec::new(),
            connection,
            model: PhantomData,
        }))
    }

    /// The next page, and the pager for the page after it, if there is one.
    async fn next(&mut self) -> Result<Option<(Vec<M>, Result<Option<Self>, Error>)>, Error> {
        let found = self
            .connection
            .search(&Search {
                base: &self.base,
                scope: self.scope,
                filter: &self.filter,
                attributes: &self.attributes,
                size_limit: None,
                page_size: Some(self.page_size),
                cookie: std::mem::take(&mut self.cookie),
            })
            .await?;

        let name = Some(self.connection.name().to_owned());
        let entries: Vec<M> = found
            .entries
            .into_iter()
            .map(|entry| {
                let mut entry = Entry::existing(entry.dn, entry.attributes, name.clone());
                entry.also_select(&self.required);
                M::from_entry(entry)
            })
            .collect();

        let rest = found.cookie.map(|cookie| Self {
            connection: self.connection.clone(),
            base: self.base.clone(),
            scope: self.scope,
            filter: self.filter.clone(),
            attributes: self.attributes.clone(),
            required: self.required.clone(),
            page_size: self.page_size,
            cookie,
            model: PhantomData,
        });

        Ok(Some((entries, Ok(rest))))
    }
}

/// A page of results to fetch. Await it for a [`Paginator`].
#[must_use = "a page is only fetched when it is awaited"]
pub struct PendingPage<M> {
    query: Query<M>,
    per_page: u64,
    page: Option<u64>,
}

impl<M> fmt::Debug for PendingPage<M> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingPage")
            .field("query", &self.query)
            .field("per_page", &self.per_page)
            .field("page", &self.page)
            .finish()
    }
}

impl<M> PendingPage<M> {
    /// Fetch this page, counted from 1, instead of the one the request asks for.
    pub fn page(mut self, page: u64) -> Self {
        self.page = Some(page.max(1));
        self
    }
}

impl<M: Model> IntoFuture for PendingPage<M> {
    type Output = Result<Paginator<M>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let page = self.page.unwrap_or_else(pagination::current_page);
            let per_page = usize::try_from(self.per_page).unwrap_or(usize::MAX);
            let skip = usize::try_from(page - 1)
                .unwrap_or(usize::MAX)
                .saturating_mul(per_page);
            let query = self.query;

            let (items, total) = if query.order.is_empty() && query.limit.is_none() {
                let mut seen = 0_usize;
                let mut items = Vec::new();
                query
                    .each_page(|entries| {
                        for entry in entries {
                            if seen >= skip && items.len() < per_page {
                                items.push(entry);
                            }
                            seen += 1;
                        }
                        true
                    })
                    .await?;
                (items, seen)
            } else {
                let mut entries = query.cast::<Entry>().get().await?;
                let total = entries.len();
                let items = entries
                    .drain(..)
                    .skip(skip)
                    .take(per_page)
                    .collect::<Vec<_>>();
                (items, total)
            };

            Ok(Paginator::new(
                items.into_iter().map(M::from_entry).collect(),
                total as u64,
                per_page as u64,
                page,
            ))
        })
    }
}

/// The `where_*` methods of the PHP package, each a shortcut for one [`filter`](Query::filter).
macro_rules! wheres {
    ($(
        $(#[$doc:meta])*
        $and:ident, $or:ident => |$attribute:ident, $value:ident| $filter:expr;
    )*) => {
        impl<M> Query<M> {
            $(
                $(#[$doc])*
                pub fn $and(self, $attribute: &str, $value: impl AsRef<[u8]>) -> Self {
                    self.filter($filter)
                }

                #[doc = concat!("Like [`", stringify!($and), "`](Self::", stringify!($and), "), joined to the query with *or*.")]
                pub fn $or(self, $attribute: &str, $value: impl AsRef<[u8]>) -> Self {
                    self.or_filter($filter)
                }
            )*
        }
    };
}

wheres! {
    /// The attribute has this value: `(attribute=value)`.
    where_equals, or_where_equals => |attribute, value| attr(attribute).eq(value);
    /// The attribute doesn't have this value: `(!(attribute=value))`.
    where_not_equals, or_where_not_equals => |attribute, value| attr(attribute).ne(value);
    /// A value starts with this text: `(attribute=value*)`.
    where_starts_with, or_where_starts_with => |attribute, value| attr(attribute).starts_with(value);
    /// No value starts with this text.
    where_not_starts_with, or_where_not_starts_with => |attribute, value| !attr(attribute).starts_with(value);
    /// A value ends with this text: `(attribute=*value)`.
    where_ends_with, or_where_ends_with => |attribute, value| attr(attribute).ends_with(value);
    /// No value ends with this text.
    where_not_ends_with, or_where_not_ends_with => |attribute, value| !attr(attribute).ends_with(value);
    /// A value contains this text: `(attribute=*value*)`.
    where_contains, or_where_contains => |attribute, value| attr(attribute).contains(value);
    /// No value contains this text.
    where_not_contains, or_where_not_contains => |attribute, value| !attr(attribute).contains(value);
    /// A value is approximately this one: `(attribute~=value)`.
    where_approximately_equals, or_where_approximately_equals => |attribute, value| attr(attribute).approx(value);
    /// A value is greater than or equal to this one: `(attribute>=value)`.
    where_greater_or_equal, or_where_greater_or_equal => |attribute, value| attr(attribute).ge(value);
    /// A value is less than or equal to this one: `(attribute<=value)`.
    where_less_or_equal, or_where_less_or_equal => |attribute, value| attr(attribute).le(value);
}

impl<M> Query<M> {
    /// The attribute has a value: `(attribute=*)`.
    pub fn where_has(self, attribute: &str) -> Self {
        self.filter(attr(attribute).exists())
    }

    /// Like [`where_has`](Self::where_has), joined to the query with *or*.
    pub fn or_where_has(self, attribute: &str) -> Self {
        self.or_filter(attr(attribute).exists())
    }

    /// The attribute has no value: `(!(attribute=*))`.
    pub fn where_not_has(self, attribute: &str) -> Self {
        self.filter(attr(attribute).missing())
    }

    /// Like [`where_not_has`](Self::where_not_has), joined to the query with *or*.
    pub fn or_where_not_has(self, attribute: &str) -> Self {
        self.or_filter(attr(attribute).missing())
    }

    /// The attribute has one of these values. An empty list finds nothing.
    pub fn where_in<V: AsRef<[u8]>>(
        self,
        attribute: &str,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        self.filter(attr(attribute).is_in(values))
    }

    /// Like [`where_in`](Self::where_in), joined to the query with *or*.
    pub fn or_where_in<V: AsRef<[u8]>>(
        self,
        attribute: &str,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        self.or_filter(attr(attribute).is_in(values))
    }

    /// A value lies between these two, both included.
    pub fn where_between(
        self,
        attribute: &str,
        from: impl AsRef<[u8]>,
        to: impl AsRef<[u8]>,
    ) -> Self {
        self.filter(attr(attribute).between(from, to))
    }

    /// Like [`where_between`](Self::where_between), joined to the query with *or*.
    pub fn or_where_between(
        self,
        attribute: &str,
        from: impl AsRef<[u8]>,
        to: impl AsRef<[u8]>,
    ) -> Self {
        self.or_filter(attr(attribute).between(from, to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter_of<M>(query: &Query<M>) -> String {
        query.to_filter().unwrap().to_string()
    }

    #[test]
    fn a_query_without_conditions_matches_every_entry() {
        assert_eq!(filter_of(&query()), "(objectClass=*)");
    }

    #[test]
    fn conditions_are_joined_left_to_right() {
        let query = query()
            .where_equals("cn", "John")
            .where_starts_with("sn", "Do")
            .or_where_equals("uid", "jdoe");

        assert_eq!(filter_of(&query), "(|(&(cn=John)(sn=Do*))(uid=jdoe))");
    }

    #[test]
    fn every_where_writes_its_condition() {
        let query = query()
            .where_not_equals("a", "1")
            .where_not_starts_with("b", "2")
            .where_ends_with("c", "3")
            .where_not_ends_with("d", "4")
            .where_contains("e", "5")
            .where_not_contains("f", "6")
            .where_approximately_equals("g", "7")
            .where_greater_or_equal("h", "8")
            .where_less_or_equal("i", "9")
            .where_has("j")
            .where_not_has("k")
            .where_in("l", ["x", "y"])
            .where_between("m", "1", "2");

        assert_eq!(
            filter_of(&query),
            "(&(!(a=1))(!(b=2*))(c=*3)(!(d=*4))(e=*5*)(!(f=*6*))(g~=7)(h>=8)(i<=9)(j=*)(!(k=*))(|(l=x)(l=y))(m>=1)(m<=2))"
        );
    }

    #[test]
    fn values_from_users_are_escaped() {
        let query = query().where_equals("uid", "*)(objectClass=*");

        assert_eq!(filter_of(&query), r"(uid=\2a\29\28objectClass=\2a)");
    }

    #[test]
    fn a_model_always_applies() {
        let query = model_query::<crate::openldap::User>()
            .where_equals("cn", "John")
            .or_where_equals("cn", "Jane");

        assert_eq!(
            filter_of(&query),
            "(&(objectClass=top)(objectClass=person)(objectClass=organizationalPerson)(objectClass=inetOrgPerson)(|(cn=John)(cn=Jane)))"
        );
    }

    fn model_query<M: Model>() -> Query<M> {
        Query::for_model()
    }

    #[test]
    fn a_raw_filter_that_does_not_parse_fails_the_query() {
        let query = model_query::<Entry>().raw_filter("(cn=John");

        assert!(matches!(
            query.to_filter(),
            Err(Error::InvalidFilter { .. })
        ));
    }

    #[test]
    fn a_raw_filter_is_combined_with_the_rest() {
        let query = model_query::<Entry>()
            .raw_filter("(|(sn=Doe)(sn=Roe))")
            .where_equals("givenName", "John");

        assert_eq!(
            filter_of(&query),
            "(&(objectClass=*)(|(sn=Doe)(sn=Roe))(givenName=John))"
        );
    }

    #[test]
    fn a_bad_attribute_name_fails_the_query() {
        let query = model_query::<Entry>().where_equals("cn)(uid=*", "x");

        assert!(matches!(
            query.to_filter(),
            Err(Error::InvalidFilter { .. })
        ));
    }

    #[test]
    fn selected_attributes_bring_what_the_query_needs() {
        let query = model_query::<crate::openldap::User>()
            .select(["cn", "mail"])
            .order_by("sn");

        assert_eq!(
            query.attributes(),
            ["cn", "mail", "objectClass", "sn", "entryUUID"]
        );
        assert_eq!(
            model_query::<crate::openldap::User>().attributes(),
            ["*", "entryUUID"]
        );
        assert_eq!(
            model_query::<crate::openldap::User>()
                .select(["1.1"])
                .attributes(),
            ["1.1"]
        );
    }

    #[test]
    fn entries_sort_by_their_first_value_in_any_letter_case() {
        let make = |cn: &str| {
            Entry::existing(
                format!("cn={cn},dc=example,dc=com"),
                vec![("cn".to_owned(), vec![cn.as_bytes().to_vec()])],
                None,
            )
        };
        let mut entries = vec![make("bob"), make("Alice"), make("carol")];

        model_query::<Entry>().order_by("cn").sort(&mut entries);
        assert_eq!(
            entries.iter().map(Entry::name).collect::<Vec<_>>(),
            ["Alice", "bob", "carol"]
        );

        model_query::<Entry>()
            .order_by_desc("cn")
            .sort(&mut entries);
        assert_eq!(
            entries.iter().map(Entry::name).collect::<Vec<_>>(),
            ["carol", "bob", "Alice"]
        );
    }
}
