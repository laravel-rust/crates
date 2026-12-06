//! Entries: a distinguished name and its attributes.

use std::collections::BTreeMap;
use std::fmt;

use serde::ser::{Serialize, SerializeMap, Serializer};

use crate::connection::{self, Connection, Modification};
use crate::dn;
use crate::error::Error;
use crate::filter::Filter;
use crate::query::Query;

/// One attribute, with its name as the directory spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attribute {
    pub(crate) name: String,
    pub(crate) values: Vec<Vec<u8>>,
}

/// An entry's attributes, found by name in any letter case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Attributes(BTreeMap<String, Attribute>);

impl Attributes {
    pub(crate) fn get(&self, name: &str) -> Option<&Attribute> {
        self.0.get(&name.to_lowercase())
    }

    pub(crate) fn set(&mut self, name: &str, values: Vec<Vec<u8>>) {
        let key = name.to_lowercase();
        if values.is_empty() {
            self.0.remove(&key);
            return;
        }

        let name = self
            .0
            .get(&key)
            .map_or_else(|| name.to_owned(), |attribute| attribute.name.clone());
        self.0.insert(key, Attribute { name, values });
    }

    pub(crate) fn push(&mut self, name: &str, value: Vec<u8>) {
        let key = name.to_lowercase();
        match self.0.get_mut(&key) {
            Some(attribute) => {
                if !attribute.values.contains(&value) {
                    attribute.values.push(value);
                }
            }
            None => {
                self.0.insert(
                    key,
                    Attribute {
                        name: name.to_owned(),
                        values: vec![value],
                    },
                );
            }
        }
    }

    pub(crate) fn remove_values(&mut self, name: &str, values: &[Vec<u8>]) {
        let key = name.to_lowercase();
        if let Some(attribute) = self.0.get_mut(&key) {
            attribute
                .values
                .retain(|value| !values.iter().any(|removed| same_value(value, removed)));
            if attribute.values.is_empty() {
                self.0.remove(&key);
            }
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Attribute> {
        self.0.values()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether two values are the same, ignoring letter case when both are text, as most
/// directory attributes do.
pub(crate) fn same_value(left: &[u8], right: &[u8]) -> bool {
    match (std::str::from_utf8(left), std::str::from_utf8(right)) {
        (Ok(left), Ok(right)) => left.to_lowercase() == right.to_lowercase(),
        _ => left == right,
    }
}

/// Values for an attribute: text, lists of text, numbers, booleans and [`Binary`] data.
///
/// `None` and an empty list stand for no value, which removes the attribute.
pub trait IntoValues {
    /// The values, as bytes.
    fn into_values(self) -> Vec<Vec<u8>>;
}

/// A binary value, such as a photo or a certificate.
///
/// ```
/// use laravel_ldap::{Binary, Entry};
///
/// let mut entry = Entry::new("uid=jdoe,ou=People,{base}");
/// entry.set("jpegPhoto", Binary(vec![0xff, 0xd8, 0xff]));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binary(pub Vec<u8>);

impl IntoValues for &str {
    fn into_values(self) -> Vec<Vec<u8>> {
        vec![self.as_bytes().to_vec()]
    }
}

impl IntoValues for String {
    fn into_values(self) -> Vec<Vec<u8>> {
        vec![self.into_bytes()]
    }
}

impl IntoValues for &String {
    fn into_values(self) -> Vec<Vec<u8>> {
        vec![self.as_bytes().to_vec()]
    }
}

impl<T: AsRef<str>> IntoValues for Vec<T> {
    fn into_values(self) -> Vec<Vec<u8>> {
        self.iter()
            .map(|value| value.as_ref().as_bytes().to_vec())
            .collect()
    }
}

impl<T: AsRef<str>> IntoValues for &[T] {
    fn into_values(self) -> Vec<Vec<u8>> {
        self.iter()
            .map(|value| value.as_ref().as_bytes().to_vec())
            .collect()
    }
}

impl<T: AsRef<str>, const N: usize> IntoValues for [T; N] {
    fn into_values(self) -> Vec<Vec<u8>> {
        self.iter()
            .map(|value| value.as_ref().as_bytes().to_vec())
            .collect()
    }
}

impl<T: IntoValues> IntoValues for Option<T> {
    fn into_values(self) -> Vec<Vec<u8>> {
        self.map(IntoValues::into_values).unwrap_or_default()
    }
}

impl IntoValues for Binary {
    fn into_values(self) -> Vec<Vec<u8>> {
        vec![self.0]
    }
}

impl IntoValues for Vec<Binary> {
    fn into_values(self) -> Vec<Vec<u8>> {
        self.into_iter().map(|binary| binary.0).collect()
    }
}

impl IntoValues for bool {
    /// LDAP's boolean syntax: `TRUE` or `FALSE`.
    fn into_values(self) -> Vec<Vec<u8>> {
        vec![if self {
            b"TRUE".to_vec()
        } else {
            b"FALSE".to_vec()
        }]
    }
}

macro_rules! integer_values {
    ($($type:ty),*) => {
        $(
            impl IntoValues for $type {
                fn into_values(self) -> Vec<Vec<u8>> {
                    vec![self.to_string().into_bytes()]
                }
            }
        )*
    };
}

integer_values!(i8, i16, i32, i64, u8, u16, u32, u64, usize, isize);

/// An entry in the directory: a distinguished name and its attributes.
///
/// Entries come from [queries](crate::Query), or from [`Entry::new`] for one that doesn't exist
/// yet. Attribute names are found in any letter case, and every attribute can hold several
/// values:
///
/// ```
/// use laravel_ldap::Entry;
///
/// let mut entry = Entry::new("uid=jdoe,ou=People,dc=example,dc=com");
/// entry
///     .set("objectClass", ["top", "person", "organizationalPerson", "inetOrgPerson"])
///     .set("cn", "John Doe")
///     .set("mail", ["jdoe@example.com", "john.doe@example.com"]);
///
/// assert_eq!(entry.first("CN"), Some("John Doe"));
/// assert_eq!(entry.values("mail").len(), 2);
/// assert_eq!(entry.name(), "jdoe");
/// assert_eq!(entry.parent_dn(), Some("ou=People,dc=example,dc=com"));
/// ```
///
/// Changes are kept until [`save`](Entry::save) sends them.
#[derive(Clone)]
pub struct Entry {
    dn: String,
    attributes: Attributes,
    /// The attributes as the directory has them, or `None` for an entry that isn't in the
    /// directory yet.
    original: Option<Attributes>,
    /// The connection the entry belongs to, or `None` for the default connection.
    connection: Option<String>,
    /// Attributes to ask for when the entry is read again, such as its model's GUID, which
    /// some directories only send when it is named.
    also_select: Vec<String>,
}

impl Entry {
    /// An entry that isn't in the directory yet. `{base}` in the DN stands for the
    /// connection's base DN. [`save`](Self::save) adds it.
    #[must_use]
    pub fn new(dn: impl Into<String>) -> Self {
        Self {
            dn: dn.into(),
            attributes: Attributes::default(),
            original: None,
            connection: None,
            also_select: Vec::new(),
        }
    }

    /// An entry as the directory sent it.
    pub(crate) fn existing(
        dn: String,
        attributes: Vec<(String, Vec<Vec<u8>>)>,
        connection: Option<String>,
    ) -> Self {
        let mut map = Attributes::default();
        for (name, values) in attributes {
            for value in values {
                map.push(&name, value);
            }
        }

        Self {
            dn,
            original: Some(map.clone()),
            attributes: map,
            connection,
            also_select: Vec::new(),
        }
    }

    /// Keep the entry on another connection than the default one, such as for a new entry
    /// that [`save`](Self::save) adds there.
    pub fn use_connection(&mut self, connection: impl Into<String>) -> &mut Self {
        self.connection = Some(connection.into());
        self
    }

    /// The name of the connection the entry belongs to, or `None` for the default one.
    #[must_use]
    pub fn connection_name(&self) -> Option<&str> {
        self.connection.as_deref()
    }

    /// The distinguished name, such as `uid=jdoe,ou=People,dc=example,dc=com`.
    #[must_use]
    pub fn dn(&self) -> &str {
        &self.dn
    }

    /// The relative distinguished name, such as `uid=jdoe`.
    #[must_use]
    pub fn rdn(&self) -> &str {
        dn::rdn(&self.dn)
    }

    /// The DN of the entry this one is in, such as `ou=People,dc=example,dc=com`.
    #[must_use]
    pub fn parent_dn(&self) -> Option<&str> {
        dn::parent(&self.dn)
    }

    /// The value of the RDN, such as `jdoe` for `uid=jdoe,ou=People,dc=example,dc=com`.
    #[must_use]
    pub fn name(&self) -> String {
        dn::rdn_parts(self.rdn())
            .map(|(_, value)| value)
            .unwrap_or_default()
    }

    /// Whether the entry is in the directory, as opposed to made with [`Entry::new`] and not
    /// saved yet.
    #[must_use]
    pub const fn exists(&self) -> bool {
        self.original.is_some()
    }

    /// The first value of an attribute, when it is text.
    #[must_use]
    pub fn first(&self, attribute: &str) -> Option<&str> {
        self.attributes
            .get(attribute)?
            .values
            .iter()
            .find_map(|value| std::str::from_utf8(value).ok())
    }

    /// The values of an attribute that are text.
    #[must_use]
    pub fn values(&self, attribute: &str) -> Vec<&str> {
        self.attributes
            .get(attribute)
            .map(|attribute| {
                attribute
                    .values
                    .iter()
                    .filter_map(|value| std::str::from_utf8(value).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The first value of an attribute, as bytes. Use it for binary attributes, such as
    /// `objectGUID` or `jpegPhoto`.
    #[must_use]
    pub fn first_bytes(&self, attribute: &str) -> Option<&[u8]> {
        self.attributes
            .get(attribute)?
            .values
            .first()
            .map(Vec::as_slice)
    }

    /// Every value of an attribute, as bytes.
    #[must_use]
    pub fn bytes(&self, attribute: &str) -> Vec<&[u8]> {
        self.attributes
            .get(attribute)
            .map(|attribute| attribute.values.iter().map(Vec::as_slice).collect())
            .unwrap_or_default()
    }

    /// Whether the attribute has a value.
    #[must_use]
    pub fn has(&self, attribute: &str) -> bool {
        self.attributes.get(attribute).is_some()
    }

    /// Whether one of the attribute's values is this one, in any letter case.
    #[must_use]
    pub fn has_value(&self, attribute: &str, value: impl AsRef<[u8]>) -> bool {
        self.attributes.get(attribute).is_some_and(|attribute| {
            attribute
                .values
                .iter()
                .any(|existing| same_value(existing, value.as_ref()))
        })
    }

    /// The names of the attributes the entry has, as the directory spells them.
    #[must_use]
    pub fn attribute_names(&self) -> Vec<&str> {
        self.attributes
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect()
    }

    /// Set an attribute's values, replacing those it had. No values removes the attribute.
    /// Nothing is sent until [`save`](Self::save).
    pub fn set(&mut self, attribute: &str, values: impl IntoValues) -> &mut Self {
        self.attributes.set(attribute, values.into_values());
        self
    }

    /// Add a value to an attribute, keeping the ones it has. Nothing is sent until
    /// [`save`](Self::save).
    pub fn push(&mut self, attribute: &str, value: impl IntoValues) -> &mut Self {
        for value in value.into_values() {
            self.attributes.push(attribute, value);
        }
        self
    }

    /// Remove an attribute. Nothing is sent until [`save`](Self::save).
    pub fn remove(&mut self, attribute: &str) -> &mut Self {
        self.attributes.set(attribute, Vec::new());
        self
    }

    /// Whether the entry has changes that [`save`](Self::save) would send.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        match &self.original {
            Some(original) => !self.changes(original).is_empty(),
            None => true,
        }
    }

    /// The names of the attributes that changed since the entry was read or saved.
    #[must_use]
    pub fn dirty(&self) -> Vec<&str> {
        let Some(original) = &self.original else {
            return self.attribute_names();
        };

        self.changes(original)
            .into_iter()
            .map(|change| match change {
                Modification::Replace(name, _)
                | Modification::Add(name, _)
                | Modification::Delete(name, _) => name,
            })
            .filter_map(|name| {
                self.attributes
                    .get(&name)
                    .or_else(|| original.get(&name))
                    .map(|attribute| attribute.name.as_str())
            })
            .collect()
    }

    /// The modifications that turn `original` into the current attributes: one replacement for
    /// each attribute whose values changed.
    fn changes(&self, original: &Attributes) -> Vec<Modification> {
        let mut changes = Vec::new();

        for attribute in self.attributes.iter() {
            let unchanged = original
                .get(&attribute.name)
                .is_some_and(|before| same_values(&before.values, &attribute.values));
            if !unchanged {
                changes.push(Modification::Replace(
                    attribute.name.clone(),
                    attribute.values.clone(),
                ));
            }
        }
        for attribute in original.iter() {
            if self.attributes.get(&attribute.name).is_none() {
                changes.push(Modification::Replace(attribute.name.clone(), Vec::new()));
            }
        }

        changes
    }

    /// The connection the entry belongs to.
    pub(crate) fn connection(&self) -> Result<Connection, Error> {
        connection::resolve(self.connection.as_deref())
    }

    /// The DN with `{base}` replaced, for a new entry.
    fn resolved_dn(&self, connection: &Connection) -> Result<String, Error> {
        let dn = dn::with_base(&self.dn, connection.base_dn());
        dn::validate(&dn)?;
        Ok(dn)
    }

    /// Send the entry's changes to the directory: add it if it is new, or else modify the
    /// attributes that changed. An entry without changes isn't sent.
    ///
    /// ```no_run
    /// # async fn example() -> Result<(), laravel_ldap::Error> {
    /// use laravel_ldap::Entry;
    ///
    /// let mut entry = Entry::new("ou=Accounting,{base}");
    /// entry.set("objectClass", ["top", "organizationalUnit"]).set("ou", "Accounting");
    /// entry.save().await?;
    ///
    /// entry.set("description", "Pays the bills");
    /// entry.save().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses the change, such as for a new entry whose DN is
    /// taken, or when the directory can't be reached.
    pub async fn save(&mut self) -> Result<(), Error> {
        let connection = self.connection()?;

        match &self.original {
            None => {
                let dn = self.resolved_dn(&connection)?;
                if self.attributes.is_empty() {
                    return Err(Error::Invalid(format!(
                        "The entry `{dn}` has no attributes. Set at least its `objectClass`."
                    )));
                }
                let attributes = self
                    .attributes
                    .iter()
                    .map(|attribute| (attribute.name.clone(), attribute.values.clone()))
                    .collect();
                connection.add(&dn, attributes).await?;
                self.dn = dn;
                self.original = Some(self.attributes.clone());
                self.read_generated(&connection).await;
                return Ok(());
            }
            Some(original) => {
                let changes = self.changes(original);
                if changes.is_empty() {
                    return Ok(());
                }
                connection.modify(&self.dn, changes).await?;
            }
        }

        self.original = Some(self.attributes.clone());
        Ok(())
    }

    /// Read the attributes the directory made for a new entry that the entry's model needs,
    /// such as its GUID. A directory that doesn't let the account read the entry leaves them
    /// out.
    async fn read_generated(&mut self, connection: &Connection) {
        if self.also_select.is_empty() {
            return;
        }
        let read = Query::<Entry>::on_connection(connection.clone())
            .select(self.also_select.clone())
            .find(&self.dn)
            .await;

        if let Ok(Some(fresh)) = read {
            for name in &self.also_select {
                let values: Vec<Vec<u8>> =
                    fresh.bytes(name).into_iter().map(<[u8]>::to_vec).collect();
                if values.is_empty() {
                    continue;
                }
                self.attributes.set(name, values.clone());
                if let Some(original) = &mut self.original {
                    original.set(name, values);
                }
            }
        }
    }

    /// Set attributes and save them in one go.
    ///
    /// # Errors
    ///
    /// Fails as [`save`](Self::save) does.
    pub async fn update<N, V>(
        &mut self,
        attributes: impl IntoIterator<Item = (N, V)>,
    ) -> Result<(), Error>
    where
        N: AsRef<str>,
        V: IntoValues,
    {
        for (name, values) in attributes {
            self.set(name.as_ref(), values);
        }
        self.save().await
    }

    /// Add values to an attribute in the directory right away, keeping the values it has.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a value the attribute already has.
    pub async fn add_values(
        &mut self,
        attribute: &str,
        values: impl IntoValues,
    ) -> Result<(), Error> {
        let values = values.into_values();
        if values.is_empty() {
            return Ok(());
        }
        self.require_existing("add values to")?;

        self.connection()?
            .modify(
                &self.dn,
                vec![Modification::Add(attribute.to_owned(), values.clone())],
            )
            .await?;

        for value in values {
            self.attributes.push(attribute, value.clone());
            if let Some(original) = &mut self.original {
                original.push(attribute, value);
            }
        }
        Ok(())
    }

    /// Remove values from an attribute in the directory right away. No values removes the
    /// whole attribute.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a value the attribute doesn't have.
    pub async fn remove_values(
        &mut self,
        attribute: &str,
        values: impl IntoValues,
    ) -> Result<(), Error> {
        let values = values.into_values();
        self.require_existing("remove values from")?;

        self.connection()?
            .modify(
                &self.dn,
                vec![Modification::Delete(attribute.to_owned(), values.clone())],
            )
            .await?;

        if values.is_empty() {
            self.attributes.set(attribute, Vec::new());
            if let Some(original) = &mut self.original {
                original.set(attribute, Vec::new());
            }
        } else {
            self.attributes.remove_values(attribute, &values);
            if let Some(original) = &mut self.original {
                original.remove_values(attribute, &values);
            }
        }
        Ok(())
    }

    /// Delete the entry from the directory. An entry with entries inside it can't be deleted;
    /// use [`delete_recursive`](Self::delete_recursive) for that.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for an entry that has entries inside it.
    pub async fn delete(&mut self) -> Result<(), Error> {
        self.require_existing("delete")?;
        self.connection()?.delete(&self.dn).await?;
        self.original = None;
        Ok(())
    }

    /// Delete the entry and every entry inside it, the deepest first.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses to delete one of them. The ones deleted before stay
    /// deleted.
    pub async fn delete_recursive(&mut self) -> Result<(), Error> {
        self.require_existing("delete")?;
        let connection = self.connection()?;

        let mut below = Query::<Entry>::on_connection(connection.clone())
            .within(&self.dn)
            .select(["1.1"])
            .filter(Filter::everything())
            .get()
            .await?;
        below.retain(|entry| !dn::same(&entry.dn, &self.dn));
        // Deeper entries have more RDNs, and go first.
        below.sort_by_key(|entry| std::cmp::Reverse(dn::rdns(&entry.dn).len()));

        for entry in &below {
            connection.delete(&entry.dn).await?;
        }
        connection.delete(&self.dn).await?;
        self.original = None;
        Ok(())
    }

    /// Give the entry a new RDN, keeping it where it is. Pass a whole RDN, as in
    /// `cn=Jane Doe`, or only the value, which keeps the RDN's attribute.
    ///
    /// ```no_run
    /// # async fn example(mut entry: laravel_ldap::Entry) -> Result<(), laravel_ldap::Error> {
    /// // cn=John Doe,ou=People,dc=example,dc=com becomes cn=Jane Doe,ou=People,dc=example,dc=com
    /// entry.rename("Jane Doe").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a name that is taken.
    pub async fn rename(&mut self, rdn: &str) -> Result<(), Error> {
        let rdn = self.new_rdn(rdn)?;
        self.move_and_rename(&rdn, None).await
    }

    /// Move the entry into another entry, keeping its RDN. `{base}` stands for the
    /// connection's base DN.
    ///
    /// ```no_run
    /// # async fn example(mut entry: laravel_ldap::Entry) -> Result<(), laravel_ldap::Error> {
    /// entry.move_to("ou=Alumni,{base}").await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a parent that doesn't exist.
    pub async fn move_to(&mut self, parent: &str) -> Result<(), Error> {
        let rdn = self.rdn().to_owned();
        let connection = self.connection()?;
        let parent = dn::with_base(parent, connection.base_dn());
        dn::validate(&parent)?;
        self.move_and_rename(&rdn, Some(&parent)).await
    }

    async fn move_and_rename(&mut self, rdn: &str, parent: Option<&str>) -> Result<(), Error> {
        self.require_existing("rename")?;
        let connection = self.connection()?;

        connection.modify_dn(&self.dn, rdn, parent).await?;

        let old = dn::rdn_parts(self.rdn()).map(|(name, value)| (name.to_owned(), value));
        let new = dn::rdn_parts(rdn).map(|(name, value)| (name.to_owned(), value));
        let parent = parent
            .map(str::to_owned)
            .or_else(|| self.parent_dn().map(str::to_owned));
        self.dn = match parent {
            Some(parent) => format!("{rdn},{parent}"),
            None => rdn.to_owned(),
        };

        // The directory replaced the old RDN value with the new one.
        if let (Some((old_name, old_value)), Some((new_name, new_value))) = (old, new) {
            for attributes in [Some(&mut self.attributes), self.original.as_mut()]
                .into_iter()
                .flatten()
            {
                attributes.remove_values(&old_name, &[old_value.clone().into_bytes()]);
                attributes.push(&new_name, new_value.clone().into_bytes());
            }
        }
        Ok(())
    }

    /// The RDN for a rename: the one given, or the current attribute with the given value.
    fn new_rdn(&self, rdn: &str) -> Result<String, Error> {
        if dn::rdn_parts(rdn).is_some() && !rdn.starts_with('=') {
            return Ok(rdn.to_owned());
        }
        let (attribute, _) = dn::rdn_parts(self.rdn()).ok_or_else(|| Error::InvalidDn {
            dn: self.dn.clone(),
            reason: "it has no RDN to rename".to_owned(),
        })?;

        Ok(format!("{attribute}={}", dn::escape_dn(rdn)))
    }

    /// Read the entry from the directory again, dropping changes that weren't saved.
    ///
    /// # Errors
    ///
    /// Fails with [`Error::NotFound`] when the entry is gone.
    pub async fn refresh(&mut self) -> Result<(), Error> {
        self.require_existing("read")?;
        let mut selects: Vec<String> = vec!["*".to_owned()];
        selects.extend(self.also_select.iter().cloned());
        selects.extend(
            self.attributes
                .iter()
                .map(|attribute| attribute.name.clone()),
        );

        let fresh = Query::<Entry>::on_connection(self.connection()?)
            .select(selects)
            .find(&self.dn)
            .await?
            .ok_or_else(|| Error::NotFound(format!("`{}`", self.dn)))?;

        self.attributes = fresh.attributes;
        self.original = fresh.original;
        Ok(())
    }

    /// Ask for these attributes too when the entry is read again.
    pub(crate) fn also_select(&mut self, attributes: &[String]) {
        for attribute in attributes {
            if !self
                .also_select
                .iter()
                .any(|known| known.eq_ignore_ascii_case(attribute))
            {
                self.also_select.push(attribute.clone());
            }
        }
    }

    fn require_existing(&self, operation: &str) -> Result<(), Error> {
        if self.original.is_none() {
            return Err(Error::Invalid(format!(
                "Can't {operation} `{}`: it isn't in the directory yet. Save it first.",
                self.dn
            )));
        }
        Ok(())
    }
}

/// Whether two lists hold the same values, in any order.
fn same_values(left: &[Vec<u8>], right: &[Vec<u8>]) -> bool {
    let mut left: Vec<&Vec<u8>> = left.iter().collect();
    let mut right: Vec<&Vec<u8>> = right.iter().collect();
    left.sort();
    right.sort();
    left == right
}

/// Whether an attribute holds a password or a password's hash, which is never shown:
/// `userPassword`, `unicodePwd`, `sambaNTPassword`, OpenLDAP's `pwdHistory`, Active Directory's
/// `ntPwdHistory` and the like.
pub(crate) fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("password")
        || name.ends_with("pwd")
        || name.contains("pwdhistory")
        || name == "supplementalcredentials"
}

impl fmt::Debug for Entry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let attributes: BTreeMap<&str, Vec<String>> = self
            .attributes
            .iter()
            .map(|attribute| {
                let values = if is_secret(&attribute.name) {
                    vec!["[FILTERED]".to_owned()]
                } else {
                    attribute
                        .values
                        .iter()
                        .map(|value| display(value))
                        .collect()
                };
                (attribute.name.as_str(), values)
            })
            .collect();

        formatter
            .debug_struct("Entry")
            .field("dn", &self.dn)
            .field("attributes", &attributes)
            .field("exists", &self.exists())
            .finish_non_exhaustive()
    }
}

/// A value as text, or as base64 when it isn't text.
fn display(value: &[u8]) -> String {
    match std::str::from_utf8(value) {
        Ok(text) => text.to_owned(),
        Err(_) => base64(value),
    }
}

/// Entries serialize as their DN and their attributes, each a list of values. Values that
/// aren't text are written in base64, and attributes that hold passwords are left out.
///
/// ```
/// use laravel_ldap::Entry;
///
/// let mut entry = Entry::new("uid=jdoe,dc=example,dc=com");
/// entry.set("cn", "John Doe").set("userPassword", "{SSHA}secret");
///
/// assert_eq!(
///     serde_json::to_string(&entry)?,
///     r#"{"dn":"uid=jdoe,dc=example,dc=com","attributes":{"cn":["John Doe"]}}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Attributes<'a>(&'a Entry);

        impl Serialize for Attributes<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let shown: Vec<&Attribute> = self
                    .0
                    .attributes
                    .iter()
                    .filter(|attribute| !is_secret(&attribute.name))
                    .collect();
                let mut map = serializer.serialize_map(Some(shown.len()))?;
                for attribute in shown {
                    let values: Vec<String> = attribute
                        .values
                        .iter()
                        .map(|value| display(value))
                        .collect();
                    map.serialize_entry(&attribute.name, &values)?;
                }
                map.end()
            }
        }

        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("dn", &self.dn)?;
        map.serialize_entry("attributes", &Attributes(self))?;
        map.end()
    }
}

/// Standard base64, with padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let triple = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                let sextet = (triple >> (18 - 6 * index)) & 0x3f;
                encoded.push(char::from(ALPHABET[sextet as usize]));
            } else {
                encoded.push('=');
            }
        }
    }

    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing() -> Entry {
        Entry::existing(
            "uid=jdoe,ou=People,dc=example,dc=com".to_owned(),
            vec![
                ("objectClass".to_owned(), vec![b"inetOrgPerson".to_vec()]),
                ("cn".to_owned(), vec![b"John Doe".to_vec()]),
                ("mail".to_owned(), vec![b"jdoe@example.com".to_vec()]),
                ("jpegPhoto".to_owned(), vec![vec![0xff, 0xd8, 0xff]]),
            ],
            None,
        )
    }

    #[test]
    fn attributes_are_found_in_any_letter_case() {
        let entry = existing();

        assert_eq!(entry.first("CN"), Some("John Doe"));
        assert_eq!(entry.values("Mail"), ["jdoe@example.com"]);
        assert!(entry.has("objectclass"));
        assert!(!entry.has("telephoneNumber"));
        assert!(entry.has_value("objectClass", "INETORGPERSON"));
        assert_eq!(entry.first("jpegPhoto"), None);
        assert_eq!(
            entry.first_bytes("jpegphoto"),
            Some(&[0xff, 0xd8, 0xff][..])
        );
        assert_eq!(
            entry.attribute_names(),
            ["cn", "jpegPhoto", "mail", "objectClass"]
        );
    }

    #[test]
    fn a_read_entry_is_clean_until_it_changes() {
        let mut entry = existing();
        assert!(entry.exists());
        assert!(!entry.is_dirty());

        entry.set("mail", "jdoe@example.com");
        assert!(!entry.is_dirty(), "the same value is no change");

        entry.set("Mail", ["jdoe@example.com", "john@example.com"]);
        entry.remove("jpegPhoto");
        entry.set("title", "Engineer");
        assert!(entry.is_dirty());
        assert_eq!(entry.dirty(), ["mail", "title", "jpegPhoto"]);

        let changes = entry.changes(entry.original.as_ref().unwrap());
        assert_eq!(
            changes,
            [
                Modification::Replace(
                    "mail".to_owned(),
                    vec![b"jdoe@example.com".to_vec(), b"john@example.com".to_vec()]
                ),
                Modification::Replace("title".to_owned(), vec![b"Engineer".to_vec()]),
                Modification::Replace("jpegPhoto".to_owned(), Vec::new()),
            ]
        );
    }

    #[test]
    fn a_new_entry_is_dirty() {
        let entry = Entry::new("cn=x,dc=example,dc=com");

        assert!(!entry.exists());
        assert!(entry.is_dirty());
    }

    #[test]
    fn values_come_from_many_types() {
        let mut entry = Entry::new("cn=x");
        entry
            .set("a", "one")
            .set("b", String::from("two"))
            .set("c", vec!["x", "y"])
            .set("d", ["p", "q", "r"])
            .set("e", 1000_u32)
            .set("f", true)
            .set("g", Some("set"))
            .set("h", None::<&str>)
            .set("i", Binary(vec![0, 159]));

        assert_eq!(entry.values("c"), ["x", "y"]);
        assert_eq!(entry.values("d").len(), 3);
        assert_eq!(entry.first("e"), Some("1000"));
        assert_eq!(entry.first("f"), Some("TRUE"));
        assert_eq!(entry.first("g"), Some("set"));
        assert!(!entry.has("h"));
        assert_eq!(entry.first_bytes("i"), Some(&[0, 159][..]));

        entry.push("c", "z").push("c", "x");
        assert_eq!(entry.values("c"), ["x", "y", "z"]);
    }

    #[test]
    fn the_dn_comes_apart() {
        let entry = Entry::new(r"cn=Doe\, John,ou=People,dc=example,dc=com");

        assert_eq!(entry.rdn(), r"cn=Doe\, John");
        assert_eq!(entry.name(), "Doe, John");
        assert_eq!(entry.parent_dn(), Some("ou=People,dc=example,dc=com"));
    }

    #[test]
    fn renaming_keeps_the_attribute_when_only_a_value_is_given() {
        let entry = Entry::new("cn=John Doe,ou=People,dc=example,dc=com");

        assert_eq!(entry.new_rdn("Jane Doe").unwrap(), "cn=Jane Doe");
        assert_eq!(entry.new_rdn("Doe, Jane").unwrap(), r"cn=Doe\, Jane");
        assert_eq!(entry.new_rdn("uid=jane").unwrap(), "uid=jane");
    }

    #[test]
    fn passwords_are_never_shown() {
        let mut entry = existing();
        entry
            .set("userPassword", "{SSHA}c2VjcmV0")
            .set("unicodePwd", "x")
            .set(
                "pwdHistory",
                "20261207000000Z#1.3.6.1.4.1.1466.115.121.1.40#6#c2VjcmV0",
            );

        let debug = format!("{entry:?}");
        assert!(!debug.contains("c2VjcmV0"));
        assert!(debug.contains("[FILTERED]"));

        let json = serde_json::to_value(&entry).unwrap();
        assert!(json["attributes"].get("userPassword").is_none());
        assert!(json["attributes"].get("unicodePwd").is_none());
        assert!(json["attributes"].get("pwdHistory").is_none());
        assert_eq!(json["attributes"]["jpegPhoto"][0], "/9j/");
        assert_eq!(json["attributes"]["cn"][0], "John Doe");
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }
}
