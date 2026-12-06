//! Models for Active Directory.
//!
//! Users are `user` entries that aren't computers, groups are `group` entries, and entries are
//! identified by their `objectGUID`, written as a GUID.

use crate::connection::Modification;
use crate::entry::Entry;
use crate::error::Error;
use crate::filter::{Filter, all, attr};
use crate::membership;
use crate::model::{Model, sid_from_bytes};
use crate::query::Query;

/// The attribute Active Directory lists group members in.
const MEMBER: [&str; 1] = ["member"];

/// The `userAccountControl` flag of a disabled account.
const ACCOUNT_DISABLE: u32 = 0x2;
/// The `userAccountControl` of an ordinary, enabled account.
const NORMAL_ACCOUNT: u32 = 0x200;

/// A user account: a `user` that isn't a `computer`.
///
/// ```no_run
/// use laravel_ldap::Model;
/// use laravel_ldap::active_directory::User;
///
/// # async fn example() -> Result<(), laravel_ldap::Error> {
/// let mut user = User::find_by("sAMAccountName", "jdoe").await?.expect("jdoe exists");
///
/// if user.is_enabled() && !user.is_member_of("cn=Finance,ou=Groups,{base}").await? {
///     user.disable();
///     user.save().await?;
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct User(Entry);

/// A security or distribution group: a `group`.
#[derive(Clone)]
pub struct Group(Entry);

/// An organizational unit: an `organizationalUnit`.
#[derive(Clone)]
pub struct OrganizationalUnit(Entry);

crate::__entry_wrapper!(User);
crate::__entry_wrapper!(Group);
crate::__entry_wrapper!(OrganizationalUnit);

impl Model for User {
    fn object_classes() -> &'static [&'static str] {
        &["top", "person", "organizationalPerson", "user"]
    }

    /// Computer accounts are users too, in Active Directory's schema; they are left out.
    fn kind() -> Filter {
        all(Self::object_classes()
            .iter()
            .map(|class| attr("objectClass").eq(*class)))
            & !attr("objectClass").eq("computer")
    }

    fn guid_key() -> &'static str {
        "objectGUID"
    }

    fn from_entry(entry: Entry) -> Self {
        Self(entry)
    }

    fn entry(&self) -> &Entry {
        &self.0
    }

    fn entry_mut(&mut self) -> &mut Entry {
        &mut self.0
    }

    fn into_entry(self) -> Entry {
        self.0
    }
}

impl Model for Group {
    fn object_classes() -> &'static [&'static str] {
        &["top", "group"]
    }

    fn guid_key() -> &'static str {
        "objectGUID"
    }

    fn from_entry(entry: Entry) -> Self {
        Self(entry)
    }

    fn entry(&self) -> &Entry {
        &self.0
    }

    fn entry_mut(&mut self) -> &mut Entry {
        &mut self.0
    }

    fn into_entry(self) -> Entry {
        self.0
    }
}

impl Model for OrganizationalUnit {
    fn object_classes() -> &'static [&'static str] {
        &["top", "organizationalUnit"]
    }

    fn guid_key() -> &'static str {
        "objectGUID"
    }

    fn from_entry(entry: Entry) -> Self {
        Self(entry)
    }

    fn entry(&self) -> &Entry {
        &self.0
    }

    fn entry_mut(&mut self) -> &mut Entry {
        &mut self.0
    }

    fn into_entry(self) -> Entry {
        self.0
    }
}

/// The `objectSid` as text, such as `S-1-5-21-1004336348-1177238915-682003330-1105`.
fn sid(entry: &Entry) -> Option<String> {
    entry.first_bytes("objectSid").and_then(sid_from_bytes)
}

impl User {
    /// The pre-Windows 2000 logon name: `sAMAccountName`.
    #[must_use]
    pub fn username(&self) -> Option<&str> {
        self.first("sAMAccountName")
    }

    /// The logon name in email form: `userPrincipalName`, such as `jdoe@example.com`.
    #[must_use]
    pub fn principal_name(&self) -> Option<&str> {
        self.first("userPrincipalName")
    }

    /// The email address: `mail`.
    #[must_use]
    pub fn email(&self) -> Option<&str> {
        self.first("mail")
    }

    /// The name to show: `displayName`, or else `cn`, or else the RDN's value.
    #[must_use]
    pub fn display_name(&self) -> String {
        self.first("displayName")
            .or_else(|| self.first("cn"))
            .map_or_else(|| self.name(), str::to_owned)
    }

    /// The security identifier, `objectSid`, as text.
    #[must_use]
    pub fn sid(&self) -> Option<String> {
        sid(&self.0)
    }

    /// The `userAccountControl` flags.
    #[must_use]
    pub fn account_control(&self) -> u32 {
        self.first("userAccountControl")
            .and_then(|flags| flags.trim().parse::<i64>().ok())
            .map_or(0, |flags| flags as u32)
    }

    /// Whether the account may sign in, as far as `userAccountControl` says.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.account_control() & ACCOUNT_DISABLE == 0
    }

    /// Whether the account is disabled.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        !self.is_enabled()
    }

    /// Enable the account. Nothing is sent until [`save`](Entry::save).
    pub fn enable(&mut self) -> &mut Self {
        let flags = self.flags() & !ACCOUNT_DISABLE;
        self.0.set("userAccountControl", flags);
        self
    }

    /// Disable the account. Nothing is sent until [`save`](Entry::save).
    pub fn disable(&mut self) -> &mut Self {
        let flags = self.flags() | ACCOUNT_DISABLE;
        self.0.set("userAccountControl", flags);
        self
    }

    /// The flags to change: the account's, or those of an ordinary account.
    fn flags(&self) -> u32 {
        match self.account_control() {
            0 => NORMAL_ACCOUNT,
            flags => flags,
        }
    }

    /// The groups that list the user as a member, as a query to narrow down or run. The
    /// user's primary group, usually *Domain Users*, isn't listed this way.
    pub fn groups(&self) -> Query<Group> {
        membership::query_near::<Group>(&self.0)
            .filter(membership::listing(&[self.dn().to_owned()], &MEMBER))
    }

    /// Every group the user is in, directly or through groups inside other groups.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn all_groups(&self) -> Result<Vec<Group>, Error> {
        membership::all_groups::<Group>(&self.0, &MEMBER).await
    }

    /// Whether the user is a member of the group with this DN, directly or through groups
    /// inside it. `{base}` stands for the base DN.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn is_member_of(&self, group: &str) -> Result<bool, Error> {
        membership::is_member_through(&self.0, group, &MEMBER).await
    }

    /// Reset the user's password, as the connection's account. Active Directory only takes
    /// passwords over TLS or StartTLS, and from an account allowed to reset them.
    ///
    /// # Errors
    ///
    /// Fails on a connection without TLS, and when the directory refuses the password, such
    /// as one its password policy doesn't allow.
    pub async fn set_password(&mut self, password: &str) -> Result<(), Error> {
        if password.is_empty() {
            return Err(Error::Invalid("Passwords can't be empty.".to_owned()));
        }
        let connection = crate::secure_connection(&self.0)?;

        connection
            .modify(
                self.dn(),
                vec![Modification::Replace(
                    "unicodePwd".to_owned(),
                    vec![encode_password(password)],
                )],
            )
            .await
    }

    /// Change the user's password with their current one, as a user does for themselves.
    ///
    /// # Errors
    ///
    /// Fails when the current password is wrong, the new one breaks the password policy, or
    /// the connection doesn't use TLS.
    pub async fn change_password(&mut self, current: &str, password: &str) -> Result<(), Error> {
        if current.is_empty() || password.is_empty() {
            return Err(Error::Invalid("Passwords can't be empty.".to_owned()));
        }
        let connection = crate::secure_connection(&self.0)?;

        connection
            .modify(
                self.dn(),
                vec![
                    Modification::Delete("unicodePwd".to_owned(), vec![encode_password(current)]),
                    Modification::Add("unicodePwd".to_owned(), vec![encode_password(password)]),
                ],
            )
            .await
    }
}

/// A password as `unicodePwd` takes it: in double quotes, in UTF-16LE.
pub(crate) fn encode_password(password: &str) -> Vec<u8> {
    format!("\"{password}\"")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// The password in a `unicodePwd` value.
pub(crate) fn decode_password(value: &[u8]) -> Option<String> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = value
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = String::from_utf16(&units).ok()?;

    text.strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
}

impl Group {
    /// The security identifier, `objectSid`, as text.
    #[must_use]
    pub fn sid(&self) -> Option<String> {
        sid(&self.0)
    }

    /// The DNs of the group's members, as the group was read.
    ///
    /// Active Directory sends at most 1500 values of `member` at a time, so for a larger group
    /// this list is incomplete.
    #[must_use]
    pub fn member_dns(&self) -> Vec<String> {
        membership::member_dns(&self.0, &MEMBER)
    }

    /// Whether the group lists this DN as a member, as the group was read.
    #[must_use]
    pub fn has_member(&self, dn: &str) -> bool {
        membership::lists(&self.0, &MEMBER, dn)
    }

    /// The members that are of kind `M`, such as `members::<User>()` for the users.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn members<M: Model>(&self) -> Result<Vec<M>, Error> {
        membership::members(&self.0, &MEMBER).await
    }

    /// Add a member, by DN, right away.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a member the group already has.
    pub async fn add_member(&mut self, dn: &str) -> Result<(), Error> {
        let dn = crate::dn::with_base(dn, self.0.connection()?.base_dn());
        self.0.add_values("member", dn).await
    }

    /// Remove a member, by DN, right away.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a DN that isn't a member.
    pub async fn remove_member(&mut self, dn: &str) -> Result<(), Error> {
        let dn = crate::dn::with_base(dn, self.0.connection()?.base_dn());
        let stored = self
            .values("member")
            .into_iter()
            .find(|listed| crate::dn::same(listed, &dn))
            .map_or(dn, str::to_owned);
        self.0.remove_values("member", stored).await
    }

    /// The groups this group is a member of.
    pub fn groups(&self) -> Query<Group> {
        membership::query_near::<Group>(&self.0)
            .filter(membership::listing(&[self.dn().to_owned()], &MEMBER))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computers_are_not_users() {
        assert_eq!(
            User::kind().to_string(),
            "(&(objectClass=top)(objectClass=person)(objectClass=organizationalPerson)(objectClass=user)(!(objectClass=computer)))"
        );
        assert_eq!(User::guid_key(), "objectGUID");
    }

    #[test]
    fn the_guid_is_written_as_a_guid() {
        let user = User::from_entry(Entry::existing(
            "cn=John Doe,cn=Users,dc=example,dc=com".to_owned(),
            vec![(
                "objectGUID".to_owned(),
                vec![vec![
                    0xd0, 0xb4, 0x0d, 0x27, 0x9d, 0x24, 0xa7, 0x46, 0x9c, 0xc5, 0xeb, 0x69, 0x5d,
                    0x9a, 0xf9, 0xac,
                ]],
            )],
            None,
        ));

        assert_eq!(
            user.guid().as_deref(),
            Some("270db4d0-249d-46a7-9cc5-eb695d9af9ac")
        );
    }

    #[test]
    fn accounts_are_enabled_and_disabled_through_their_flags() {
        let mut user = User::make("cn=John Doe,cn=Users,dc=example,dc=com");
        assert!(user.is_enabled());

        user.disable();
        assert_eq!(user.first("userAccountControl"), Some("514"));
        assert!(user.is_disabled());

        user.enable();
        assert_eq!(user.first("userAccountControl"), Some("512"));
        assert!(user.is_enabled());

        user.set("userAccountControl", 66048_u32);
        user.disable();
        assert_eq!(user.first("userAccountControl"), Some("66050"));
    }

    #[test]
    fn passwords_are_quoted_utf16() {
        let encoded = encode_password("Pässw0rd");

        assert_eq!(&encoded[..4], &[b'"', 0, b'P', 0]);
        assert_eq!(decode_password(&encoded).as_deref(), Some("Pässw0rd"));
        assert_eq!(decode_password(b"abc"), None);
    }
}
