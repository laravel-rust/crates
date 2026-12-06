//! Group membership: which groups list an entry, directly or through other groups.

use std::collections::HashSet;

use crate::dn;
use crate::entry::Entry;
use crate::error::Error;
use crate::filter::{Filter, any, attr};
use crate::model::Model;
use crate::query::Query;

/// The attributes that list a group's members in the directories this crate knows:
/// `member` (`groupOfNames`, Active Directory) and `uniqueMember` (`groupOfUniqueNames`).
pub(crate) const MEMBER_ATTRIBUTES: [&str; 2] = ["member", "uniqueMember"];

/// How deep nested groups are followed.
const MAX_DEPTH: usize = 32;

/// How many DNs go into one search for the groups that list them.
const BATCH: usize = 50;

/// Entries that list one of these DNs in one of these attributes.
pub(crate) fn listing(dns: &[String], attributes: &[&str]) -> Filter {
    any(dns.iter().flat_map(|dn| {
        attributes
            .iter()
            .map(move |attribute| attr(*attribute).eq(dn.as_str()))
    }))
}

/// A query for `G` on the connection `entry` belongs to.
pub(crate) fn query_near<G: Model>(entry: &Entry) -> Query<G> {
    match entry.connection_name() {
        Some(connection) => G::query().on(connection),
        None => G::query(),
    }
}

/// The groups of kind `G` that list the entry as a member, directly or through groups inside
/// them, nearest first. `visit` sees each group once and stops the walk by returning `false`.
pub(crate) async fn walk<G: Model>(
    entry: &Entry,
    attributes: &[&str],
    mut visit: impl FnMut(&G) -> bool,
) -> Result<(), Error> {
    let mut seen: HashSet<String> = HashSet::from([dn::normalize(entry.dn())]);
    let mut frontier = vec![entry.dn().to_owned()];

    for _ in 0..MAX_DEPTH {
        if frontier.is_empty() {
            break;
        }
        let mut next = Vec::new();
        for batch in frontier.chunks(BATCH) {
            let groups = query_near::<G>(entry)
                .filter(listing(batch, attributes))
                .get()
                .await?;
            for group in groups {
                if !seen.insert(dn::normalize(group.entry().dn())) {
                    continue;
                }
                next.push(group.entry().dn().to_owned());
                if !visit(&group) {
                    return Ok(());
                }
            }
        }
        frontier = next;
    }

    Ok(())
}

/// Every group of kind `G` the entry is in, directly or through other groups.
pub(crate) async fn all_groups<G: Model>(
    entry: &Entry,
    attributes: &[&str],
) -> Result<Vec<G>, Error> {
    let mut groups = Vec::new();
    walk::<G>(entry, attributes, |group| {
        groups.push(group.clone());
        true
    })
    .await?;
    Ok(groups)
}

/// Whether the entry is a member of the group with this DN, directly or through groups inside
/// it. `{base}` stands for the base DN.
pub(crate) async fn is_member(entry: &Entry, group: &str) -> Result<bool, Error> {
    is_member_through(entry, group, &MEMBER_ATTRIBUTES).await
}

pub(crate) async fn is_member_through(
    entry: &Entry,
    group: &str,
    attributes: &[&str],
) -> Result<bool, Error> {
    let connection = entry.connection()?;
    let target = dn::with_base(group, connection.base_dn());
    let mut found = false;

    walk::<Entry>(entry, attributes, |candidate| {
        found = dn::same(candidate.dn(), &target);
        !found
    })
    .await?;

    Ok(found)
}

/// The DNs a group lists as members, in these attributes.
pub(crate) fn member_dns(group: &Entry, attributes: &[&str]) -> Vec<String> {
    attributes
        .iter()
        .flat_map(|attribute| group.values(attribute))
        .map(str::to_owned)
        .collect()
}

/// The members of a group that are entries of kind `M`. Members that are gone, or of another
/// kind, are left out.
pub(crate) async fn members<M: Model>(group: &Entry, attributes: &[&str]) -> Result<Vec<M>, Error> {
    let mut members = Vec::new();
    for dn in member_dns(group, attributes) {
        if let Some(member) = query_near::<M>(group).find(&dn).await? {
            members.push(member);
        }
    }
    Ok(members)
}

/// Whether the group lists this DN as a member, as the group was read.
pub(crate) fn lists(group: &Entry, attributes: &[&str], member: &str) -> bool {
    member_dns(group, attributes)
        .iter()
        .any(|listed| dn::same(listed, member))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_listing_members_are_found_by_either_attribute() {
        let filter = listing(&["uid=a,dc=example,dc=com".to_owned()], &MEMBER_ATTRIBUTES);

        assert_eq!(
            filter.to_string(),
            "(|(member=uid=a,dc=example,dc=com)(uniqueMember=uid=a,dc=example,dc=com))"
        );
    }

    #[test]
    fn listed_members_are_compared_as_dns() {
        let group = Entry::existing(
            "cn=staff,dc=example,dc=com".to_owned(),
            vec![(
                "member".to_owned(),
                vec![b"UID=jdoe, ou=People,dc=example,dc=com".to_vec()],
            )],
            None,
        );

        assert!(lists(
            &group,
            &MEMBER_ATTRIBUTES,
            "uid=jdoe,ou=people,dc=example,dc=com"
        ));
        assert!(!lists(
            &group,
            &MEMBER_ATTRIBUTES,
            "uid=x,ou=people,dc=example,dc=com"
        ));
    }
}
