//! Models for OpenLDAP, and for directories that follow the same standard schema, such as
//! 389 Directory Server.
//!
//! Users are `inetOrgPerson` entries, groups are `groupOfNames` or `groupOfUniqueNames`, and
//! entries are identified by their `entryUUID`.

use crate::entry::Entry;
use crate::error::Error;
use crate::filter::{Filter, attr};
use crate::membership::{self, MEMBER_ATTRIBUTES};
use crate::model::Model;
use crate::query::Query;

/// A person who can sign in: an `inetOrgPerson`.
///
/// ```no_run
/// use laravel_ldap::Model;
/// use laravel_ldap::openldap::User;
///
/// # async fn example() -> Result<(), laravel_ldap::Error> {
/// let user = User::find_by("uid", "jdoe").await?.expect("jdoe exists");
///
/// println!("{} <{}>", user.display_name(), user.email().unwrap_or_default());
/// for group in user.groups().get().await? {
///     println!("member of {}", group.name());
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct User(Entry);

/// A group: a `groupOfNames`, or a `groupOfUniqueNames`. New groups are `groupOfNames`.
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
        &["top", "person", "organizationalPerson", "inetOrgPerson"]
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
        &["top", "groupOfNames"]
    }

    fn kind() -> Filter {
        attr("objectClass").eq("groupOfNames") | attr("objectClass").eq("groupOfUniqueNames")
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

impl User {
    /// The user name: `uid`.
    #[must_use]
    pub fn username(&self) -> Option<&str> {
        self.first("uid")
    }

    /// The email address: the first `mail`.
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

    /// The groups that list the user as a member, as a query to narrow down or run.
    pub fn groups(&self) -> Query<Group> {
        membership::query_near::<Group>(&self.0).filter(membership::listing(
            &[self.dn().to_owned()],
            &MEMBER_ATTRIBUTES,
        ))
    }

    /// Every group the user is in, directly or through groups inside other groups.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn all_groups(&self) -> Result<Vec<Group>, Error> {
        membership::all_groups::<Group>(&self.0, &MEMBER_ATTRIBUTES).await
    }

    /// Whether the user is a member of the group with this DN, directly or through groups
    /// inside it. `{base}` stands for the base DN.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn is_member_of(&self, group: &str) -> Result<bool, Error> {
        membership::is_member_through(&self.0, group, &MEMBER_ATTRIBUTES).await
    }

    /// Set the user's password, as the connection's account. The server hashes it, by the
    /// Password Modify extended operation (RFC 3062). The connection must use TLS or
    /// StartTLS.
    ///
    /// # Errors
    ///
    /// Fails on a connection without TLS, and when the server refuses, such as when the
    /// connection's account may not change passwords.
    pub async fn set_password(&mut self, password: &str) -> Result<(), Error> {
        password_modify(&self.0, None, password).await
    }

    /// Change the user's password, with their current one, as a user does for themselves.
    /// The connection must use TLS or StartTLS.
    ///
    /// # Errors
    ///
    /// Fails when the current password is wrong, the new one breaks the server's password
    /// policy, or the connection doesn't use TLS.
    pub async fn change_password(&mut self, current: &str, password: &str) -> Result<(), Error> {
        password_modify(&self.0, Some(current), password).await
    }
}

async fn password_modify(user: &Entry, current: Option<&str>, password: &str) -> Result<(), Error> {
    if password.is_empty() || current.is_some_and(str::is_empty) {
        return Err(Error::Invalid("Passwords can't be empty.".to_owned()));
    }
    let connection = crate::secure_connection(user)?;
    connection
        .password_modify(user.dn(), current, password)
        .await
}

impl Group {
    /// The attribute the group lists its members in: `uniqueMember` for a
    /// `groupOfUniqueNames`, `member` otherwise.
    #[must_use]
    pub fn member_attribute(&self) -> &'static str {
        if self.has_value("objectClass", "groupOfUniqueNames") {
            "uniqueMember"
        } else {
            "member"
        }
    }

    /// The DNs of the group's members, as the group was read.
    #[must_use]
    pub fn member_dns(&self) -> Vec<String> {
        membership::member_dns(&self.0, &MEMBER_ATTRIBUTES)
    }

    /// Whether the group lists this DN as a member, as the group was read.
    #[must_use]
    pub fn has_member(&self, dn: &str) -> bool {
        membership::lists(&self.0, &MEMBER_ATTRIBUTES, dn)
    }

    /// The members that are of kind `M`, such as `members::<User>()` for the users, or
    /// `members::<Entry>()` for every member. Each member is read from the directory.
    ///
    /// # Errors
    ///
    /// Fails when the directory can't be searched.
    pub async fn members<M: Model>(&self) -> Result<Vec<M>, Error> {
        membership::members(&self.0, &MEMBER_ATTRIBUTES).await
    }

    /// Add a member, by DN, right away.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a member the group already has.
    pub async fn add_member(&mut self, dn: &str) -> Result<(), Error> {
        let attribute = self.member_attribute();
        let dn = crate::dn::with_base(dn, self.0.connection()?.base_dn());
        self.0.add_values(attribute, dn).await
    }

    /// Remove a member, by DN, right away. A `groupOfNames` must keep at least one member,
    /// so OpenLDAP refuses to remove the last one.
    ///
    /// # Errors
    ///
    /// Fails when the directory refuses, such as for a DN that isn't a member.
    pub async fn remove_member(&mut self, dn: &str) -> Result<(), Error> {
        let attribute = self.member_attribute();
        let dn = crate::dn::with_base(dn, self.0.connection()?.base_dn());
        // The group may spell the DN differently; remove the value as it is stored.
        let stored = self
            .values(attribute)
            .into_iter()
            .find(|listed| crate::dn::same(listed, &dn))
            .map_or(dn, str::to_owned);
        self.0.remove_values(attribute, stored).await
    }

    /// The groups this group is a member of.
    pub fn groups(&self) -> Query<Group> {
        membership::query_near::<Group>(&self.0).filter(membership::listing(
            &[self.dn().to_owned()],
            &MEMBER_ATTRIBUTES,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_are_inet_org_people() {
        assert_eq!(
            User::kind().to_string(),
            "(&(objectClass=top)(objectClass=person)(objectClass=organizationalPerson)(objectClass=inetOrgPerson))"
        );
        assert_eq!(User::guid_key(), "entryUUID");
    }

    #[test]
    fn groups_are_either_kind_of_group() {
        assert_eq!(
            Group::kind().to_string(),
            "(|(objectClass=groupOfNames)(objectClass=groupOfUniqueNames))"
        );

        let mut group = Group::make("cn=staff,dc=example,dc=com");
        assert_eq!(group.member_attribute(), "member");
        group.set("objectClass", ["top", "groupOfUniqueNames"]);
        assert_eq!(group.member_attribute(), "uniqueMember");
    }

    #[test]
    fn the_display_name_falls_back_to_the_common_name() {
        let mut user = User::make("uid=jdoe,ou=People,dc=example,dc=com");
        assert_eq!(user.display_name(), "jdoe");

        user.set("cn", "John Doe");
        assert_eq!(user.display_name(), "John Doe");

        user.set("displayName", "Johnny");
        assert_eq!(user.display_name(), "Johnny");
    }
}
