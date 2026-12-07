//! The query builder for messages: the PHP package's `WhereQuery`.

use std::collections::HashMap;
use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::pagination::Paginator;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ZonedDateTime, tz};

use crate::client::Client;
use crate::config::{Fetch, FetchOrder, Sequence};
use crate::connection::{Conn, Content, Ids, Items};
use crate::error::Error;
use crate::message::{Fetching, Message, MessageCollection};
use crate::search::{self, Criterion};

/// How many messages one `FETCH` asks for.
const FETCH_CHUNK: usize = 100;

/// A date to search by: a `Date`, a `Timestamp` or a `ZonedDateTime`, or a string such as
/// `2026-12-07` or `07-Dec-2026`. IMAP compares dates only, without the time of day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchDate(Result<Date, String>);

impl From<Date> for SearchDate {
    fn from(date: Date) -> Self {
        Self(Ok(date))
    }
}

impl From<ZonedDateTime> for SearchDate {
    fn from(date: ZonedDateTime) -> Self {
        Self(Ok(date.date()))
    }
}

impl From<&ZonedDateTime> for SearchDate {
    fn from(date: &ZonedDateTime) -> Self {
        Self(Ok(date.date()))
    }
}

impl From<Timestamp> for SearchDate {
    fn from(timestamp: Timestamp) -> Self {
        Self(Ok(timestamp.to_zoned_datetime(tz::TimeZone::UTC).date()))
    }
}

impl From<&str> for SearchDate {
    fn from(value: &str) -> Self {
        Self(search::parse_date(value).ok_or_else(|| value.to_owned()))
    }
}

impl From<String> for SearchDate {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

/// A search for messages in a folder, and how to fetch them.
///
/// Build it with [`Folder::query`](crate::Folder::query), narrow it with the `where_*`
/// methods, which all have to match, and fetch with [`get`](Self::get),
/// [`paginate`](Self::paginate) or [`chunked`](Self::chunked):
///
/// ```no_run
/// # async fn example(inbox: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
/// let messages = inbox
///     .query()
///     .where_unseen()
///     .where_from("billing@example.com")
///     .where_since("2026-12-01")
///     .fetch_order_desc()
///     .limit(10, 1)
///     .get()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use = "a query does nothing until it is run"]
pub struct Query {
    client: Client,
    folder: String,
    criteria: Vec<Criterion>,
    error: Option<Error>,
    limit: Option<usize>,
    page: usize,
    fetch: Fetch,
    fetch_body: bool,
    fetch_flags: bool,
    fetch_order: FetchOrder,
    sequence: Sequence,
    soft_fail: bool,
}

impl fmt::Debug for Query {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Query")
            .field("account", &self.client.name())
            .field("folder", &self.folder)
            .field("criteria", &self.to_imap())
            .field("limit", &self.limit)
            .field("page", &self.page)
            .field("fetch", &self.fetch)
            .field("fetch_body", &self.fetch_body)
            .field("fetch_flags", &self.fetch_flags)
            .field("fetch_order", &self.fetch_order)
            .field("sequence", &self.sequence)
            .field("soft_fail", &self.soft_fail)
            .finish()
    }
}

impl Query {
    pub(crate) fn new(client: Client, folder: String) -> Self {
        let options = client.options().clone();
        Self {
            client,
            folder,
            criteria: Vec::new(),
            error: None,
            limit: None,
            page: 1,
            fetch: options.fetch,
            fetch_body: options.fetch_body,
            fetch_flags: options.fetch_flags,
            fetch_order: options.fetch_order,
            sequence: options.sequence,
            soft_fail: options.soft_fail,
        }
    }

    /// A blank query on the same folder, for a group of criteria.
    fn nested(&self) -> Self {
        Self {
            criteria: Vec::new(),
            error: None,
            ..self.clone()
        }
    }

    pub(crate) fn criterion(mut self, criterion: Criterion) -> Self {
        self.criteria.push(criterion);
        self
    }

    fn invalid(mut self, message: String) -> Self {
        self.error.get_or_insert(Error::InvalidCriteria(message));
        self
    }

    fn date(
        self,
        key: &str,
        date: impl Into<SearchDate>,
        make: impl FnOnce(Date) -> Criterion,
    ) -> Self {
        match date.into().0 {
            Ok(date) => self.criterion(make(date)),
            Err(value) => self.invalid(format!(
                "`{key}` needs a date such as `2026-12-07` or `07-Dec-2026`, not `{value}`"
            )),
        }
    }

    /// Every message (`ALL`). A query without criteria finds every message too.
    pub fn where_all(self) -> Self {
        self.criterion(Criterion::All)
    }

    /// Messages that were answered (`ANSWERED`).
    pub fn where_answered(self) -> Self {
        self.criterion(Criterion::Answered)
    }

    /// Messages with this string in `Bcc` (`BCC`).
    pub fn where_bcc(self, value: &str) -> Self {
        self.criterion(Criterion::Bcc(value.to_owned()))
    }

    /// Messages that arrived before this date (`BEFORE`).
    pub fn where_before(self, date: impl Into<SearchDate>) -> Self {
        self.date("BEFORE", date, Criterion::Before)
    }

    /// Messages with this string in their body (`BODY`).
    pub fn where_body(self, value: &str) -> Self {
        self.criterion(Criterion::Body(value.to_owned()))
    }

    /// Messages with this string in `Cc` (`CC`).
    pub fn where_cc(self, value: &str) -> Self {
        self.criterion(Criterion::Cc(value.to_owned()))
    }

    /// Messages flagged as deleted (`DELETED`).
    pub fn where_deleted(self) -> Self {
        self.criterion(Criterion::Deleted)
    }

    /// Messages that are flagged (`FLAGGED`).
    pub fn where_flagged(self) -> Self {
        self.criterion(Criterion::Flagged)
    }

    /// Messages with this string in `From` (`FROM`).
    pub fn where_from(self, value: &str) -> Self {
        self.criterion(Criterion::From(value.to_owned()))
    }

    /// Messages with this keyword (`KEYWORD`).
    pub fn where_keyword(self, keyword: &str) -> Self {
        self.criterion(Criterion::Keyword(keyword.to_owned()))
    }

    /// Messages that are recent and unread (`NEW`).
    pub fn where_new(self) -> Self {
        self.criterion(Criterion::New)
    }

    /// Messages that are not recent (`OLD`).
    pub fn where_old(self) -> Self {
        self.criterion(Criterion::Old)
    }

    /// Messages that arrived on this date (`ON`).
    pub fn where_on(self, date: impl Into<SearchDate>) -> Self {
        self.date("ON", date, Criterion::On)
    }

    /// Messages that arrived since the folder was last opened (`RECENT`).
    pub fn where_recent(self) -> Self {
        self.criterion(Criterion::Recent)
    }

    /// Messages that were read (`SEEN`).
    pub fn where_seen(self) -> Self {
        self.criterion(Criterion::Seen)
    }

    /// Messages that arrived on or after this date (`SINCE`).
    pub fn where_since(self, date: impl Into<SearchDate>) -> Self {
        self.date("SINCE", date, Criterion::Since)
    }

    /// Messages with this string in their subject (`SUBJECT`).
    pub fn where_subject(self, value: &str) -> Self {
        self.criterion(Criterion::Subject(value.to_owned()))
    }

    /// Messages with this string in their headers or body (`TEXT`).
    pub fn where_text(self, value: &str) -> Self {
        self.criterion(Criterion::Text(value.to_owned()))
    }

    /// Messages with this string in `To` (`TO`).
    pub fn where_to(self, value: &str) -> Self {
        self.criterion(Criterion::To(value.to_owned()))
    }

    /// Messages that weren't answered (`UNANSWERED`).
    pub fn where_unanswered(self) -> Self {
        self.criterion(Criterion::Unanswered)
    }

    /// Messages not flagged as deleted (`UNDELETED`).
    pub fn where_undeleted(self) -> Self {
        self.criterion(Criterion::Undeleted)
    }

    /// Messages that aren't flagged (`UNFLAGGED`).
    pub fn where_unflagged(self) -> Self {
        self.criterion(Criterion::Unflagged)
    }

    /// Messages without this keyword (`UNKEYWORD`).
    pub fn where_unkeyword(self, keyword: &str) -> Self {
        self.criterion(Criterion::Unkeyword(keyword.to_owned()))
    }

    /// Messages that weren't read (`UNSEEN`).
    pub fn where_unseen(self) -> Self {
        self.criterion(Criterion::Unseen)
    }

    /// The message with this UID (`UID`).
    pub fn where_uid(self, uid: u32) -> Self {
        self.criterion(Criterion::Uid(uid.to_string()))
    }

    /// The messages with these UIDs.
    pub fn where_uid_in(self, uids: impl IntoIterator<Item = u32>) -> Self {
        let uids: Vec<u32> = uids.into_iter().collect();
        if uids.is_empty() {
            // No UID matches nothing; UID 0 never exists.
            return self.criterion(Criterion::Uid("0".to_owned()));
        }
        self.criterion(Criterion::Uid(search::sequence_set(&uids)))
    }

    /// Messages with this string in a header field (`HEADER`). An empty string finds every
    /// message that has the field.
    pub fn where_header(self, name: &str, value: &str) -> Self {
        self.criterion(Criterion::Header(name.to_owned(), value.to_owned()))
    }

    /// The message with this `Message-ID`, with or without angle brackets.
    pub fn where_message_id(self, message_id: &str) -> Self {
        self.where_header("Message-ID", message_id.trim().trim_matches(['<', '>']))
    }

    /// The messages that reply to the message with this `Message-ID`.
    pub fn where_in_reply_to(self, message_id: &str) -> Self {
        self.where_header("In-Reply-To", message_id.trim().trim_matches(['<', '>']))
    }

    /// Messages in this language, by `Content-Language`, such as `en` or `de-CH`.
    pub fn where_language(self, language: &str) -> Self {
        self.where_header("Content-Language", language)
    }

    /// Messages a spam filter didn't flag: `X-Spam-Flag: NO`.
    pub fn where_no_x_spam(self) -> Self {
        self.where_header("X-Spam-Flag", "NO")
    }

    /// Messages a spam filter flagged: `X-Spam-Flag: YES`.
    pub fn where_is_x_spam(self) -> Self {
        self.where_header("X-Spam-Flag", "YES")
    }

    /// Search keys as IMAP writes them, sent as they are: the PHP package's
    /// `where('CUSTOM ...')`. Use it for what the other methods don't cover, such as
    /// `LARGER 100000` or Gmail's `X-GM-RAW "has:attachment"`.
    pub fn where_raw(self, criteria: &str) -> Self {
        if criteria.trim().is_empty() {
            return self;
        }
        self.criterion(Criterion::Raw(criteria.trim().to_owned()))
    }

    /// One criterion by its IMAP name, as the PHP package's `where('SUBJECT', 'Hello')` takes
    /// it: one of `ALL`, `ANSWERED`, `BCC`, `BEFORE`, `BODY`, `CC`, `DELETED`, `FLAGGED`,
    /// `FROM`, `KEYWORD`, `NEW`, `OLD`, `ON`, `RECENT`, `SEEN`, `SINCE`, `SUBJECT`, `TEXT`,
    /// `TO`, `UNANSWERED`, `UNDELETED`, `UNFLAGGED`, `UNKEYWORD`, `UNSEEN` and `UID`, or
    /// `CUSTOM` followed by raw search keys. `NOT`, `OR` and `AND` take a group of criteria
    /// instead: use [`where_not`](Self::where_not), [`or_where`](Self::or_where) and
    /// [`and_where`](Self::and_where).
    ///
    /// A name that isn't one of these fails the query with
    /// [`Error::InvalidCriteria`](crate::Error::InvalidCriteria) when it runs.
    pub fn where_criteria(self, criteria: &str, value: Option<&str>) -> Self {
        let name = criteria.trim();
        let upper = name.to_ascii_uppercase();
        if let Some(raw) = upper.strip_prefix("CUSTOM ").map(|_| &name[7..]) {
            return self.where_raw(raw);
        }
        let needs =
            |query: Self| query.invalid(format!("The search criterion `{upper}` needs a value."));
        match (upper.as_str(), value) {
            ("ALL", _) => self.where_all(),
            ("ANSWERED", _) => self.where_answered(),
            ("DELETED", _) => self.where_deleted(),
            ("FLAGGED", _) => self.where_flagged(),
            ("NEW", _) => self.where_new(),
            ("OLD", _) => self.where_old(),
            ("RECENT", _) => self.where_recent(),
            ("SEEN", _) => self.where_seen(),
            ("UNANSWERED", _) => self.where_unanswered(),
            ("UNDELETED", _) => self.where_undeleted(),
            ("UNFLAGGED", _) => self.where_unflagged(),
            ("UNSEEN", _) => self.where_unseen(),
            ("BCC", Some(value)) => self.where_bcc(value),
            ("BEFORE", Some(value)) => self.where_before(value),
            ("BODY", Some(value)) => self.where_body(value),
            ("CC", Some(value)) => self.where_cc(value),
            ("FROM", Some(value)) => self.where_from(value),
            ("KEYWORD", Some(value)) => self.where_keyword(value),
            ("ON", Some(value)) => self.where_on(value),
            ("SINCE", Some(value)) => self.where_since(value),
            ("SUBJECT", Some(value)) => self.where_subject(value),
            ("TEXT", Some(value)) => self.where_text(value),
            ("TO", Some(value)) => self.where_to(value),
            ("UNKEYWORD", Some(value)) => self.where_unkeyword(value),
            ("UID", Some(value)) => {
                let set = value.trim();
                if !set.is_empty()
                    && set
                        .chars()
                        .all(|c| c.is_ascii_digit() || matches!(c, ',' | ':' | '*'))
                {
                    self.criterion(Criterion::Uid(set.to_owned()))
                } else {
                    self.invalid(format!("`UID {value}` needs UIDs such as `4` or `1,5:9`."))
                }
            }
            (
                "BCC" | "BEFORE" | "BODY" | "CC" | "FROM" | "KEYWORD" | "ON" | "SINCE" | "SUBJECT"
                | "TEXT" | "TO" | "UNKEYWORD" | "UID",
                None,
            ) => needs(self),
            ("NOT" | "OR" | "AND", _) => self.invalid(format!(
                "`{upper}` takes a group of criteria: use `where_not`, `or_where` or `and_where`."
            )),
            _ => self.invalid(format!("Invalid IMAP search criterion: `{name}`.")),
        }
    }

    /// Messages that match none of the criteria `group` adds (`NOT`).
    ///
    /// ```no_run
    /// # fn example(query: laravel_imap_client::Query) {
    /// let not_from_the_boss = query.where_not(|query| query.where_from("boss@example.com"));
    /// # }
    /// ```
    pub fn where_not(self, group: impl FnOnce(Query) -> Query) -> Self {
        let nested = group(self.nested());
        let Self {
            criteria, error, ..
        } = nested;
        let mut query = self;
        if let Some(error) = error {
            query.error.get_or_insert(error);
        }
        query.criterion(Criterion::Not(criteria))
    }

    /// Messages that match any of the criteria `group` adds (`OR`).
    ///
    /// ```no_run
    /// # fn example(query: laravel_imap_client::Query) {
    /// let from_either = query.or_where(|query| {
    ///     query.where_from("alice@example.com").where_from("bob@example.com")
    /// });
    /// # }
    /// ```
    pub fn or_where(self, group: impl FnOnce(Query) -> Query) -> Self {
        let nested = group(self.nested());
        let Self {
            criteria, error, ..
        } = nested;
        let mut query = self;
        if let Some(error) = error {
            query.error.get_or_insert(error);
        }
        match criteria
            .into_iter()
            .map(|criterion| vec![criterion])
            .reduce(|left, right| vec![Criterion::Or(left, right)])
        {
            Some(any) => query.criterion(Criterion::Group(any)),
            None => query,
        }
    }

    /// Messages that match all of the criteria `group` adds, as one group, such as inside
    /// [`or_where`](Self::or_where).
    pub fn and_where(self, group: impl FnOnce(Query) -> Query) -> Self {
        let nested = group(self.nested());
        let Self {
            criteria, error, ..
        } = nested;
        let mut query = self;
        if let Some(error) = error {
            query.error.get_or_insert(error);
        }
        if criteria.is_empty() {
            return query;
        }
        query.criterion(Criterion::Group(criteria))
    }

    /// Apply `then` when `condition` holds.
    pub fn when(self, condition: bool, then: impl FnOnce(Query) -> Query) -> Self {
        if condition { then(self) } else { self }
    }

    /// Apply `then` unless `condition` holds.
    pub fn unless(self, condition: bool, then: impl FnOnce(Query) -> Query) -> Self {
        if condition { self } else { then(self) }
    }

    /// Fetch at most `limit` messages, the `page`-th of them, from 1.
    pub fn limit(mut self, limit: usize, page: usize) -> Self {
        self.limit = (limit > 0).then_some(limit);
        self.page = page.max(1);
        self
    }

    /// Leave the messages unread, whatever `IMAP_FETCH` says.
    pub fn leave_unread(mut self) -> Self {
        self.fetch = Fetch::Peek;
        self
    }

    /// Mark the messages as read as they are fetched, whatever `IMAP_FETCH` says.
    pub fn mark_as_read(mut self) -> Self {
        self.fetch = Fetch::MarkAsRead;
        self
    }

    /// Fetch the bodies, or only the headers.
    pub fn fetch_body(mut self, fetch: bool) -> Self {
        self.fetch_body = fetch;
        self
    }

    /// Fetch the flags, or not.
    pub fn fetch_flags(mut self, fetch: bool) -> Self {
        self.fetch_flags = fetch;
        self
    }

    /// Return the messages in this order.
    pub fn fetch_order(mut self, order: FetchOrder) -> Self {
        self.fetch_order = order;
        self
    }

    /// Return the messages in the folder's order, usually oldest first.
    pub fn fetch_order_asc(self) -> Self {
        self.fetch_order(FetchOrder::Asc)
    }

    /// Return the messages in reverse, usually newest first.
    pub fn fetch_order_desc(self) -> Self {
        self.fetch_order(FetchOrder::Desc)
    }

    /// Leave out messages that can't be read instead of failing; they are in
    /// [`MessageCollection::errors`].
    pub fn soft_fail(mut self, soft_fail: bool) -> Self {
        self.soft_fail = soft_fail;
        self
    }

    /// Number messages by UID or by sequence number, whatever `IMAP_SEQUENCE` says.
    pub fn sequence(mut self, sequence: Sequence) -> Self {
        self.sequence = sequence;
        self
    }

    /// The search as IMAP writes it, such as `UNSEEN FROM "jane@example.com"`: the PHP
    /// package's `generate_query`. Strings outside ASCII are shown in quotes, though they are
    /// sent as literals.
    #[must_use]
    pub fn to_imap(&self) -> String {
        search::render(&self.criteria).display()
    }

    fn check(&self) -> Result<(), Error> {
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn by_uid(&self) -> bool {
        self.sequence == Sequence::Uid
    }

    /// Open the folder and search it.
    async fn search(&self) -> Result<(Conn, Vec<u32>), Error> {
        self.check()?;
        let mut conn = self.client.conn().await?;
        conn.open(&self.folder).await?;
        let ids = conn.search(&self.criteria, self.by_uid()).await?;
        Ok((conn, ids))
    }

    /// The UIDs, or the sequence numbers, of the matching messages, in ascending order,
    /// without fetching the messages: the PHP package's `search()`.
    ///
    /// # Errors
    ///
    /// Fails when the folder can't be opened, a criterion isn't valid, or the server refuses
    /// the search.
    pub async fn ids(&self) -> Result<Vec<u32>, Error> {
        Ok(self.search().await?.1)
    }

    /// How many messages match.
    ///
    /// # Errors
    ///
    /// Fails as [`ids`](Self::ids) does.
    pub async fn count(&self) -> Result<usize, Error> {
        Ok(self.ids().await?.len())
    }

    /// The matching messages, in the fetch order, within the limit.
    ///
    /// # Errors
    ///
    /// Fails as [`ids`](Self::ids) does, or when a message can't be read and the query
    /// doesn't [`soft_fail`](Self::soft_fail).
    pub async fn get(&self) -> Result<MessageCollection, Error> {
        let (mut conn, mut ids) = self.search().await?;
        let total = ids.len();
        if self.fetch_order == FetchOrder::Desc {
            ids.reverse();
        }
        let page = match self.limit {
            Some(limit) => ids
                .into_iter()
                .skip((self.page - 1).saturating_mul(limit))
                .take(limit)
                .collect(),
            None => ids,
        };
        Ok(self.populate(&mut conn, &page).await?.with_total(total))
    }

    /// The matching messages whose UIDs, or sequence numbers, `keep` accepts: the PHP
    /// package's `filter`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn filter(&self, keep: impl Fn(u32) -> bool) -> Result<MessageCollection, Error> {
        let (mut conn, mut ids) = self.search().await?;
        ids.retain(|id| keep(*id));
        if self.fetch_order == FetchOrder::Desc {
            ids.reverse();
        }
        self.populate(&mut conn, &ids).await
    }

    /// The matching messages with a UID above `uid`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn get_by_uid_greater(&self, uid: u32) -> Result<MessageCollection, Error> {
        self.clone()
            .sequence(Sequence::Uid)
            .filter(|id| id > uid)
            .await
    }

    /// The matching messages with a UID of at least `uid`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn get_by_uid_greater_or_equal(&self, uid: u32) -> Result<MessageCollection, Error> {
        self.clone()
            .sequence(Sequence::Uid)
            .filter(|id| id >= uid)
            .await
    }

    /// The matching messages with a UID below `uid`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn get_by_uid_lower(&self, uid: u32) -> Result<MessageCollection, Error> {
        self.clone()
            .sequence(Sequence::Uid)
            .filter(|id| id < uid)
            .await
    }

    /// The matching messages with a UID of at most `uid`.
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does.
    pub async fn get_by_uid_lower_or_equal(&self, uid: u32) -> Result<MessageCollection, Error> {
        self.clone()
            .sequence(Sequence::Uid)
            .filter(|id| id <= uid)
            .await
    }

    /// One page of the matching messages, in the fetch order, as Laravel's `Paginator`: the
    /// page the request asks for with `?page=`, unless [`page`](PendingPage::page) says.
    ///
    /// ```no_run
    /// # async fn example(inbox: laravel_imap_client::Folder) -> Result<(), laravel_imap_client::Error> {
    /// let page = inbox.query().where_unseen().paginate(15).await?;
    /// let second = inbox.query().paginate(15).page(2).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn paginate(&self, per_page: usize) -> PendingPage {
        PendingPage {
            query: self.clone(),
            per_page: per_page.max(1),
            page: None,
        }
    }

    /// Fetch the matching messages `chunk_size` at a time, from chunk `start_chunk` (from 1),
    /// and hand each chunk to `callback` with its number, so that a large folder isn't held in
    /// memory at once.
    ///
    /// ```no_run
    /// # async fn example(inbox: laravel_imap_client::Folder) -> laravel::Result<()> {
    /// inbox
    ///     .query()
    ///     .where_all()
    ///     .chunked(50, 1, async |messages, chunk| {
    ///         tracing::info!(chunk, count = messages.len(), "archiving");
    ///         Ok(())
    ///     })
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`get`](Self::get) does, or with the callback's error, which stops the chunks.
    pub async fn chunked<F, Fut>(
        &self,
        chunk_size: usize,
        start_chunk: usize,
        mut callback: F,
    ) -> laravel::Result<()>
    where
        F: FnMut(MessageCollection, usize) -> Fut,
        Fut: Future<Output = laravel::Result<()>>,
    {
        let chunk_size = chunk_size.max(1);
        let start_chunk = start_chunk.max(1);
        let (mut conn, mut ids) = self.search().await?;
        if self.fetch_order == FetchOrder::Desc {
            ids.reverse();
        }
        let total = ids.len();
        for (index, chunk) in ids.chunks(chunk_size).enumerate().skip(start_chunk - 1) {
            let messages = self.populate(&mut conn, chunk).await?.with_total(total);
            callback(messages, index + 1).await?;
        }
        Ok(())
    }

    /// The message with this UID, or sequence number, as `IMAP_SEQUENCE` says: the PHP
    /// package's `getMessage`. The query's criteria don't apply.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::MessageNotFound`](crate::Error::MessageNotFound) when there's none.
    pub async fn get_message(&self, id: u32) -> Result<Message, Error> {
        self.check()?;
        let mut conn = self.client.conn().await?;
        conn.open(&self.folder).await?;
        self.populate(&mut conn, &[id])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::MessageNotFound {
                folder: crate::utf7::decode(&self.folder),
                id,
            })
    }

    /// The message with this UID.
    ///
    /// # Errors
    ///
    /// Fails as [`get_message`](Self::get_message) does.
    pub async fn get_message_by_uid(&self, uid: u32) -> Result<Message, Error> {
        self.clone().sequence(Sequence::Uid).get_message(uid).await
    }

    /// The message with this sequence number.
    ///
    /// # Errors
    ///
    /// Fails as [`get_message`](Self::get_message) does.
    pub async fn get_message_by_msgn(&self, msgn: u32) -> Result<Message, Error> {
        self.clone()
            .sequence(Sequence::Msgn)
            .get_message(msgn)
            .await
    }

    /// Fetch these messages, in this order.
    async fn populate(&self, conn: &mut Conn, ids: &[u32]) -> Result<MessageCollection, Error> {
        let uid = self.by_uid();
        let items = Items {
            content: if self.fetch_body {
                Content::Full
            } else {
                Content::Header
            },
            mark_as_read: self.fetch == Fetch::MarkAsRead,
            flags: self.fetch_flags,
        };

        let mut fetched = HashMap::new();
        for chunk in ids.chunks(FETCH_CHUNK) {
            for message in conn
                .fetch(
                    Ids {
                        numbers: chunk,
                        uid,
                    },
                    items,
                )
                .await?
            {
                let id = if uid { message.uid } else { message.msgn };
                fetched.insert(id, message);
            }
        }

        let fetching = Fetching {
            client: self.client.clone(),
            folder: self.folder.clone(),
            sequence: self.sequence,
            fetch: self.fetch,
            has_body: self.fetch_body,
        };
        let mut messages = Vec::with_capacity(ids.len());
        let mut errors = Vec::new();
        for id in ids {
            let Some(message) = fetched.remove(id) else {
                // Expunged since the search.
                continue;
            };
            match Message::from_fetched(&fetching, message, messages.len()) {
                Ok(message) => messages.push(message),
                Err(error) if self.soft_fail => errors.push((*id, error)),
                Err(error) => return Err(error),
            }
        }
        Ok(MessageCollection::new(
            messages,
            self.client.options().message_key,
            errors,
        ))
    }
}

/// A page of messages to fetch: say which page, then await it.
#[must_use = "nothing is fetched until the page is awaited"]
pub struct PendingPage {
    query: Query,
    per_page: usize,
    page: Option<u64>,
}

impl fmt::Debug for PendingPage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingPage")
            .field("query", &self.query)
            .field("per_page", &self.per_page)
            .field("page", &self.page)
            .finish()
    }
}

impl PendingPage {
    /// Fetch this page, from 1, instead of the one the request asks for.
    pub fn page(mut self, page: u64) -> Self {
        self.page = Some(page.max(1));
        self
    }
}

impl IntoFuture for PendingPage {
    type Output = Result<Paginator<Message>, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        let page = self.page.unwrap_or_else(laravel::pagination::current_page);
        Box::pin(async move {
            let per_page = self.per_page;
            let page_index = usize::try_from(page).unwrap_or(usize::MAX);
            let messages = self.query.limit(per_page, page_index).get().await?;
            let total = messages.total() as u64;
            Ok(Paginator::new(
                messages.into_vec(),
                total,
                per_page as u64,
                page,
            ))
        })
    }
}
