//! Models: kinds of entries, such as users and groups.

use std::future::Future;

use crate::entry::{Entry, IntoValues};
use crate::error::Error;
use crate::filter::{Filter, all, attr};
use crate::query::Query;

/// A kind of directory entry, such as a user or a group: the object classes that pick it out
/// of the directory, and the attribute that identifies it for good.
///
/// The crate comes with models for [OpenLDAP](crate::openldap) and
/// [Active Directory](crate::active_directory), and [`Entry`] is the model of any entry. Declare
/// more with [`model!`](crate::model!). Every model dereferences to its [`Entry`].
///
/// ```no_run
/// use laravel_ldap::Model;
/// use laravel_ldap::openldap::User;
///
/// # async fn example() -> Result<(), laravel_ldap::Error> {
/// let everyone = User::all().await?;
/// let john = User::find_by("uid", "jdoe").await?;
/// let same = User::find("uid=jdoe,ou=People,{base}").await?;
/// # Ok(())
/// # }
/// ```
pub trait Model: Clone + Send + Sync + Sized + 'static {
    /// The object classes a new entry of this kind is created with.
    fn object_classes() -> &'static [&'static str];

    /// The filter that finds entries of this kind: by default, entries that have every one of
    /// the object classes.
    #[must_use]
    fn kind() -> Filter {
        let classes = Self::object_classes();
        if classes.is_empty() {
            return Filter::everything();
        }

        all(classes.iter().map(|class| attr("objectClass").eq(*class)))
    }

    /// The attribute that holds the entry's unique identifier, which stays the same when the
    /// entry is renamed or moved: `entryUUID` unless the model says otherwise. Queries always
    /// ask for it.
    #[must_use]
    fn guid_key() -> &'static str {
        "entryUUID"
    }

    /// The connection the model's entries are on, or `None` for the default connection.
    #[must_use]
    fn connection() -> Option<&'static str> {
        None
    }

    /// The model of an entry.
    fn from_entry(entry: Entry) -> Self;

    /// The model's entry.
    fn entry(&self) -> &Entry;

    /// The model's entry, to change.
    fn entry_mut(&mut self) -> &mut Entry;

    /// The model's entry, given up.
    fn into_entry(self) -> Entry;

    /// The entry's unique identifier, written as text. An Active Directory `objectGUID` is
    /// written as a GUID, such as `270db4d0-249d-46a7-9cc5-eb695d9af9ac`.
    #[must_use]
    fn guid(&self) -> Option<String> {
        let key = Self::guid_key();
        if key.eq_ignore_ascii_case("objectGUID") {
            return self.entry().first_bytes(key).and_then(guid_from_bytes);
        }

        self.entry().first(key).map(str::to_owned)
    }

    /// The filter that finds the entry with this identifier, or `None` when it can't be one.
    #[must_use]
    fn guid_filter(guid: &str) -> Option<Filter> {
        let key = Self::guid_key();
        if key.eq_ignore_ascii_case("objectGUID") {
            return guid_to_bytes(guid).map(|bytes| attr(key).eq(bytes));
        }

        (!guid.is_empty()).then(|| attr(key).eq(guid))
    }

    /// A query for entries of this kind.
    fn query() -> Query<Self> {
        Query::for_model()
    }

    /// A query for entries of this kind on another connection.
    fn on(connection: &str) -> Query<Self> {
        Self::query().on(connection)
    }

    /// Every entry of this kind.
    fn all() -> impl Future<Output = Result<Vec<Self>, Error>> + Send {
        Self::query().get()
    }

    /// The entry of this kind with this DN. `{base}` stands for the base DN.
    fn find(dn: &str) -> impl Future<Output = Result<Option<Self>, Error>> + Send {
        Self::query().find(dn)
    }

    /// The entry of this kind with this DN, or [`Error::NotFound`], which answers a request
    /// with `404`.
    fn find_or_fail(dn: &str) -> impl Future<Output = Result<Self, Error>> + Send {
        Self::query().find_or_fail(dn)
    }

    /// The first entry of this kind whose attribute has this value, or [`Error::NotFound`].
    fn find_by_or_fail(
        attribute: &str,
        value: impl AsRef<[u8]> + Send,
    ) -> impl Future<Output = Result<Self, Error>> + Send {
        Self::query().find_by_or_fail(attribute, value)
    }

    /// The first entry of this kind whose attribute has this value.
    fn find_by(
        attribute: &str,
        value: impl AsRef<[u8]> + Send,
    ) -> impl Future<Output = Result<Option<Self>, Error>> + Send {
        Self::query().find_by(attribute, value)
    }

    /// The entry of this kind with this unique identifier.
    fn find_by_guid(guid: &str) -> impl Future<Output = Result<Option<Self>, Error>> + Send {
        Self::query().find_by_guid(guid)
    }

    /// A new entry of this kind, with its object classes, that isn't in the directory yet.
    /// `{base}` in the DN stands for the base DN.
    fn make(dn: impl Into<String>) -> Self {
        let mut entry = Entry::new(dn);
        entry.also_select(&[Self::guid_key().to_owned()]);
        if !Self::object_classes().is_empty() {
            entry.set("objectClass", Self::object_classes().to_vec());
        }
        if let Some(connection) = Self::connection() {
            entry.use_connection(connection);
        }
        Self::from_entry(entry)
    }

    /// Make a new entry of this kind with these attributes, and add it to the directory.
    ///
    /// ```no_run
    /// use laravel_ldap::Model;
    /// use laravel_ldap::openldap::User;
    ///
    /// # async fn example() -> Result<(), laravel_ldap::Error> {
    /// let user = User::create(
    ///     "uid=jdoe,ou=People,{base}",
    ///     [("cn", "John Doe"), ("sn", "Doe"), ("mail", "jdoe@example.com")],
    /// )
    /// .await?;
    /// # Ok(())
    /// # }
    /// ```
    fn create<N, V>(
        dn: impl Into<String>,
        attributes: impl IntoIterator<Item = (N, V)>,
    ) -> impl Future<Output = Result<Self, Error>> + Send
    where
        N: AsRef<str>,
        V: IntoValues,
    {
        let mut model = Self::make(dn);
        for (name, values) in attributes {
            model.entry_mut().set(name.as_ref(), values);
        }

        async move {
            model.entry_mut().save().await?;
            Ok(model)
        }
    }
}

impl Model for Entry {
    fn object_classes() -> &'static [&'static str] {
        &[]
    }

    fn from_entry(entry: Entry) -> Self {
        entry
    }

    fn entry(&self) -> &Entry {
        self
    }

    fn entry_mut(&mut self) -> &mut Entry {
        self
    }

    fn into_entry(self) -> Entry {
        self
    }
}

/// An Active Directory `objectGUID` as text. Its first three parts are stored little-endian.
pub(crate) fn guid_from_bytes(bytes: &[u8]) -> Option<String> {
    let bytes: &[u8; 16] = bytes.try_into().ok()?;
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut text = String::with_capacity(36);
    for (position, index) in order.iter().enumerate() {
        if matches!(position, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push_str(&format!("{:02x}", bytes[*index]));
    }
    Some(text)
}

/// The bytes of an Active Directory `objectGUID` written as text, with or without dashes and
/// braces.
pub(crate) fn guid_to_bytes(guid: &str) -> Option<Vec<u8>> {
    let hex: String = guid
        .chars()
        .filter(|character| !matches!(character, '-' | '{' | '}'))
        .collect();
    if hex.len() != 32 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }

    let written: Vec<u8> = (0..16)
        .map(|index| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16))
        .collect::<Result<_, _>>()
        .ok()?;
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];

    Some(order.iter().map(|index| written[*index]).collect())
}

/// An `objectSid` as text, such as `S-1-5-21-1004336348-1177238915-682003330-512`.
pub(crate) fn sid_from_bytes(bytes: &[u8]) -> Option<String> {
    let revision = *bytes.first()?;
    let count = usize::from(*bytes.get(1)?);
    let authority = bytes
        .get(2..8)?
        .iter()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));

    let mut text = format!("S-{revision}-{authority}");
    for index in 0..count {
        let start = 8 + index * 4;
        let part: [u8; 4] = bytes.get(start..start + 4)?.try_into().ok()?;
        text.push_str(&format!("-{}", u32::from_le_bytes(part)));
    }
    Some(text)
}

/// Declare a model for another kind of entry, as the PHP package does with a class that
/// extends `Model`.
///
/// ```
/// use laravel_ldap::Model;
///
/// laravel_ldap::model! {
///     /// Printers, as Active Directory publishes them.
///     pub struct Printer {
///         object_classes: ["top", "leaf", "connectionPoint", "printQueue"],
///         guid_key: "objectGUID",
///     }
/// }
///
/// let printer = Printer::make("cn=Floor 2,ou=Printers,{base}");
/// assert!(printer.has_value("objectClass", "printQueue"));
/// ```
///
/// After the object classes, `guid_key` names the identifying attribute (`entryUUID` when
/// left out) and `connection` names a connection other than the default one. The model
/// dereferences to its [`Entry`], and serializes as one.
#[macro_export]
macro_rules! model {
    (
        $(#[$meta:meta])*
        $visibility:vis struct $name:ident {
            object_classes: [$($class:expr),* $(,)?]
            $(, guid_key: $guid:expr)?
            $(, connection: $connection:expr)?
            $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone)]
        $visibility struct $name($crate::Entry);

        impl $crate::Model for $name {
            fn object_classes() -> &'static [&'static str] {
                &[$($class),*]
            }

            $(
                fn guid_key() -> &'static str {
                    $guid
                }
            )?

            $(
                fn connection() -> ::std::option::Option<&'static str> {
                    ::std::option::Option::Some($connection)
                }
            )?

            fn from_entry(entry: $crate::Entry) -> Self {
                Self(entry)
            }

            fn entry(&self) -> &$crate::Entry {
                &self.0
            }

            fn entry_mut(&mut self) -> &mut $crate::Entry {
                &mut self.0
            }

            fn into_entry(self) -> $crate::Entry {
                self.0
            }
        }

        $crate::__entry_wrapper!($name);
    };
}

/// The traits every model shares with its entry.
#[doc(hidden)]
#[macro_export]
macro_rules! __entry_wrapper {
    ($name:ident) => {
        impl ::std::ops::Deref for $name {
            type Target = $crate::Entry;

            fn deref(&self) -> &$crate::Entry {
                &self.0
            }
        }

        impl ::std::ops::DerefMut for $name {
            fn deref_mut(&mut self) -> &mut $crate::Entry {
                &mut self.0
            }
        }

        impl ::std::fmt::Debug for $name {
            fn fmt(&self, formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                formatter
                    .debug_tuple(::std::stringify!($name))
                    .field(&self.0)
                    .finish()
            }
        }

        impl $crate::__private::serde::Serialize for $name {
            fn serialize<S: $crate::__private::serde::Serializer>(
                &self,
                serializer: S,
            ) -> ::std::result::Result<S::Ok, S::Error> {
                $crate::__private::serde::Serialize::serialize(&self.0, serializer)
            }
        }

        impl ::std::convert::From<$name> for $crate::Entry {
            fn from(model: $name) -> $crate::Entry {
                model.0
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_active_directory_guid_round_trips() {
        let bytes = [
            0xd0, 0xb4, 0x0d, 0x27, 0x9d, 0x24, 0xa7, 0x46, 0x9c, 0xc5, 0xeb, 0x69, 0x5d, 0x9a,
            0xf9, 0xac,
        ];

        let text = guid_from_bytes(&bytes).unwrap();
        assert_eq!(text, "270db4d0-249d-46a7-9cc5-eb695d9af9ac");
        assert_eq!(guid_to_bytes(&text).unwrap(), bytes);
        assert_eq!(
            guid_to_bytes("{270DB4D0-249D-46A7-9CC5-EB695D9AF9AC}").unwrap(),
            bytes
        );
        assert_eq!(guid_to_bytes("not a guid"), None);
        assert_eq!(guid_from_bytes(&bytes[..15]), None);
    }

    #[test]
    fn a_sid_is_written_as_text() {
        let bytes = [
            1, 5, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 0xdc, 0xf4, 0xdc, 0x3b, 0x83, 0x3d, 0x2b, 0x46,
            0x82, 0x8b, 0xa6, 0x28, 0x00, 0x02, 0x00, 0x00,
        ];

        assert_eq!(
            sid_from_bytes(&bytes).unwrap(),
            "S-1-5-21-1004336348-1177238915-682003330-512"
        );
        assert_eq!(sid_from_bytes(&bytes[..10]), None);
    }

    crate::model! {
        /// A model for the test.
        pub(crate) struct Printer {
            object_classes: ["top", "printQueue"],
            guid_key: "objectGUID",
            connection: "corp",
        }
    }

    #[test]
    fn a_declared_model_has_what_it_was_given() {
        assert_eq!(Printer::object_classes(), ["top", "printQueue"]);
        assert_eq!(Printer::guid_key(), "objectGUID");
        assert_eq!(Printer::connection(), Some("corp"));
        assert_eq!(
            Printer::kind().to_string(),
            "(&(objectClass=top)(objectClass=printQueue))"
        );

        let printer = Printer::make("cn=Floor 2,dc=example,dc=com");
        assert_eq!(printer.connection_name(), Some("corp"));
        assert_eq!(printer.values("objectClass"), ["top", "printQueue"]);
        assert!(!printer.exists());

        assert_eq!(
            Printer::guid_filter("270db4d0-249d-46a7-9cc5-eb695d9af9ac")
                .unwrap()
                .to_string(),
            r"(objectGUID=\d0\b4\0d\27\9d\24\a7\46\9c\c5\eb\69\5d\9a\f9\ac)"
        );
        assert_eq!(Printer::guid_filter("x"), None);
    }

    #[test]
    fn any_entry_is_a_model() {
        assert_eq!(Entry::kind().to_string(), "(objectClass=*)");
        assert_eq!(Entry::guid_key(), "entryUUID");
        assert_eq!(
            Entry::guid_filter("abc").unwrap().to_string(),
            "(entryUUID=abc)"
        );
        assert_eq!(Entry::guid_filter(""), None);
    }
}
