//! A directory kept in memory, which answers like a server for tests.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use laravel::context::Context;
use laravel::time::Timestamp;

use crate::active_directory::decode_password;
use crate::connection::{BindFailure, Modification, Page, RawEntry, Search, SearchScope};
use crate::dn;
use crate::entry::{Attributes, same_value};
use crate::error::Error;
use crate::filter::{Filter, Node};

/// The superclasses of the object classes the models use, so that `(objectClass=person)`
/// finds an entry stored with only `inetOrgPerson`, as OpenLDAP and Active Directory do.
const SUPERCLASSES: [(&str, &str); 7] = [
    ("inetorgperson", "organizationalperson"),
    ("organizationalperson", "person"),
    ("user", "organizationalperson"),
    ("computer", "user"),
    ("person", "top"),
    ("groupofnames", "top"),
    ("organizationalunit", "top"),
];

/// Attributes whose values are DNs, compared as DNs.
const DN_ATTRIBUTES: [&str; 9] = [
    "member",
    "uniquemember",
    "memberof",
    "manager",
    "owner",
    "seealso",
    "secretary",
    "entrydn",
    "distinguishedname",
];

/// One stored entry.
#[derive(Debug, Clone)]
struct Stored {
    dn: String,
    attributes: Attributes,
    uuid: String,
    created: String,
    modified: String,
    /// The password set through Active Directory's `unicodePwd`.
    unicode_password: Option<String>,
}

#[derive(Debug, Default)]
struct State {
    entries: BTreeMap<String, Stored>,
    acting_as: HashSet<String>,
    bind_failures: HashMap<String, BindFailure>,
    binds: Vec<(String, bool)>,
}

/// The fake directory of one connection.
#[derive(Debug)]
pub(crate) struct FakeDirectory {
    base_dn: String,
    state: Mutex<State>,
}

impl FakeDirectory {
    pub(crate) fn new(base_dn: &str) -> Self {
        Self {
            base_dn: base_dn.to_owned(),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn base_dn(&self) -> &str {
        &self.base_dn
    }

    /// Whether this DN stands for an entry that exists without being stored: the base DN and
    /// the entries above it.
    fn implied(&self, dn: &str) -> bool {
        !self.base_dn.is_empty() && (dn::same(dn, &self.base_dn) || dn::is_below(&self.base_dn, dn))
    }

    pub(crate) fn act_as(&self, dn: &str) {
        self.state().acting_as.insert(dn::normalize(dn));
    }

    pub(crate) fn fail_bind(&self, dn: &str, code: u32, message: &str) {
        self.state().bind_failures.insert(
            dn::normalize(dn),
            BindFailure {
                code,
                message: message.to_owned(),
            },
        );
    }

    /// Every bind of a user, with whether it succeeded.
    pub(crate) fn binds(&self) -> Vec<(String, bool)> {
        self.state().binds.clone()
    }

    /// Every stored entry, as a search with `*` and `+` returns it.
    pub(crate) fn entries(&self) -> Vec<RawEntry> {
        let state = self.state();
        state
            .entries
            .values()
            .map(|stored| project(&state, stored, &["*".to_owned(), "+".to_owned()]))
            .collect()
    }

    /// One stored entry.
    pub(crate) fn entry(&self, dn: &str) -> Option<RawEntry> {
        let state = self.state();
        state
            .entries
            .get(&dn::normalize(dn))
            .map(|stored| project(&state, stored, &["*".to_owned(), "+".to_owned()]))
    }

    pub(crate) fn search(&self, search: &Search<'_>) -> Result<Page, Error> {
        let filter = Filter::parse(search.filter)?;
        let state = self.state();

        if search.base.is_empty() && search.scope == SearchScope::Base {
            return Ok(Page {
                entries: vec![self.root_dse()],
                cookie: None,
            });
        }
        if !self.implied(search.base) && !state.entries.contains_key(&dn::normalize(search.base)) {
            return Ok(Page::default());
        }

        let matched: Vec<&Stored> = state
            .entries
            .values()
            .filter(|stored| match search.scope {
                SearchScope::Base => dn::same(&stored.dn, search.base),
                SearchScope::OneLevel => {
                    dn::parent(&stored.dn).is_some_and(|parent| dn::same(parent, search.base))
                }
                SearchScope::Subtree => {
                    dn::same(&stored.dn, search.base) || dn::is_below(&stored.dn, search.base)
                }
            })
            .filter(|stored| matches(&state, stored, &filter.0))
            .collect();

        let offset = cookie_offset(&search.cookie);
        let mut end = matched.len();
        if let Some(size) = search.page_size {
            end = end.min(offset.saturating_add(size as usize));
        }
        if let Some(limit) = search.size_limit {
            end = end.min(offset.saturating_add(limit));
        }

        let entries = matched
            .get(offset..end)
            .unwrap_or_default()
            .iter()
            .map(|stored| project(&state, stored, search.attributes))
            .collect();
        let cookie =
            (search.page_size.is_some() && end < matched.len() && search.size_limit.is_none())
                .then(|| (end as u64).to_le_bytes().to_vec());

        Ok(Page { entries, cookie })
    }

    fn root_dse(&self) -> RawEntry {
        RawEntry {
            dn: String::new(),
            attributes: vec![
                ("objectClass".to_owned(), vec![b"top".to_vec()]),
                (
                    "namingContexts".to_owned(),
                    vec![self.base_dn.as_bytes().to_vec()],
                ),
                ("supportedLDAPVersion".to_owned(), vec![b"3".to_vec()]),
                (
                    "supportedControl".to_owned(),
                    vec![b"1.2.840.113556.1.4.319".to_vec()],
                ),
                (
                    "supportedExtension".to_owned(),
                    vec![b"1.3.6.1.4.1.4203.1.11.1".to_vec()],
                ),
                (
                    "vendorName".to_owned(),
                    vec![b"laravel-ldap fake directory".to_vec()],
                ),
            ],
        }
    }

    pub(crate) fn add(
        &self,
        dn: &str,
        attributes: Vec<(String, Vec<Vec<u8>>)>,
    ) -> Result<(), Error> {
        dn::validate(dn)?;
        let mut state = self.state();
        let key = dn::normalize(dn);
        let refuse = |code: u32, text: &str| Err(Error::operation("add", dn, code, text));

        if state.entries.contains_key(&key) {
            return refuse(68, "");
        }
        if let Some(parent) = dn::parent(dn)
            && !self.implied(parent)
            && !state.entries.contains_key(&dn::normalize(parent))
        {
            return refuse(32, "the parent entry doesn't exist");
        }

        let mut stored_attributes = Attributes::default();
        for (name, values) in attributes {
            for value in values {
                stored_attributes.push(&name, value);
            }
        }
        if stored_attributes.get("objectClass").is_none() {
            return refuse(65, "no objectClass attribute");
        }
        // OpenLDAP adds the value the RDN names when the entry lacks it.
        if check_naming(dn, &stored_attributes).is_err()
            && let Some((name, value)) = dn::rdn_parts(dn::rdn(dn))
        {
            stored_attributes.push(name, value.into_bytes());
        }

        let now = generalized_time();
        let mut stored = Stored {
            dn: dn.to_owned(),
            attributes: stored_attributes,
            uuid: laravel::str::uuid().to_string(),
            created: now.clone(),
            modified: now,
            unicode_password: None,
        };
        if let Some(password) = stored
            .attributes
            .get("unicodePwd")
            .and_then(|attribute| attribute.values.first())
            .and_then(|value| decode_password(value))
        {
            stored.unicode_password = Some(password);
            stored.attributes.set("unicodePwd", Vec::new());
        }

        state.entries.insert(key, stored);
        Ok(())
    }

    pub(crate) fn modify(&self, dn: &str, changes: Vec<Modification>) -> Result<(), Error> {
        let mut state = self.state();
        let refuse = |code: u32, text: &str| Err(Error::operation("modify", dn, code, text));
        let Some(stored) = state.entries.get_mut(&dn::normalize(dn)) else {
            return refuse(32, "");
        };

        let mut changed = stored.clone();
        for change in changes {
            match change {
                Modification::Add(name, values) if name.eq_ignore_ascii_case("unicodePwd") => {
                    changed.unicode_password =
                        values.first().and_then(|value| decode_password(value));
                }
                Modification::Replace(name, values) if name.eq_ignore_ascii_case("unicodePwd") => {
                    changed.unicode_password =
                        values.first().and_then(|value| decode_password(value));
                }
                Modification::Delete(name, values) if name.eq_ignore_ascii_case("unicodePwd") => {
                    let given = values.first().and_then(|value| decode_password(value));
                    if given.is_none() || given != changed.unicode_password {
                        return refuse(
                            19,
                            "0000052D: AtrErr: DSID-03191083, #1: 0: 0000052D: data 56",
                        );
                    }
                    changed.unicode_password = None;
                }
                Modification::Add(name, values) => {
                    for value in values {
                        if changed.attributes.get(&name).is_some_and(|attribute| {
                            attribute
                                .values
                                .iter()
                                .any(|existing| same_value(existing, &value))
                        }) {
                            return refuse(
                                20,
                                &format!("modify/add: {name}: value #0 already exists"),
                            );
                        }
                        changed.attributes.push(&name, value);
                    }
                }
                Modification::Delete(name, values) => {
                    let Some(attribute) = changed.attributes.get(&name) else {
                        return refuse(16, &format!("modify/delete: {name}: no such attribute"));
                    };
                    if values.is_empty() {
                        changed.attributes.set(&name, Vec::new());
                    } else {
                        for value in &values {
                            if !attribute
                                .values
                                .iter()
                                .any(|existing| same_stored(&name, existing, value))
                            {
                                return refuse(
                                    16,
                                    &format!("modify/delete: {name}: no such value"),
                                );
                            }
                        }
                        let remaining: Vec<Vec<u8>> = attribute
                            .values
                            .iter()
                            .filter(|existing| {
                                !values
                                    .iter()
                                    .any(|value| same_stored(&name, existing, value))
                            })
                            .cloned()
                            .collect();
                        changed.attributes.set(&name, remaining);
                    }
                }
                Modification::Replace(name, values) => changed.attributes.set(&name, values),
            }
        }

        if changed.attributes.get("objectClass").is_none() {
            return refuse(65, "no objectClass attribute");
        }
        if let Err(text) = check_naming(dn, &changed.attributes) {
            return refuse(67, &text);
        }
        if group_lost_its_last_member(&changed.attributes) {
            return refuse(
                65,
                "object class 'groupOfNames' requires attribute 'member'",
            );
        }

        changed.modified = generalized_time();
        *stored = changed;
        Ok(())
    }

    pub(crate) fn delete(&self, dn: &str) -> Result<(), Error> {
        let mut state = self.state();
        let key = dn::normalize(dn);
        if !state.entries.contains_key(&key) {
            return Err(Error::operation("delete", dn, 32, ""));
        }
        if state
            .entries
            .values()
            .any(|stored| dn::parent(&stored.dn).is_some_and(|parent| dn::same(parent, dn)))
        {
            return Err(Error::operation(
                "delete",
                dn,
                66,
                "subordinate objects must be deleted first",
            ));
        }

        state.entries.remove(&key);
        Ok(())
    }

    pub(crate) fn modify_dn(&self, dn: &str, rdn: &str, parent: Option<&str>) -> Result<(), Error> {
        let mut state = self.state();
        let refuse = |code: u32, text: &str| Err(Error::operation("rename", dn, code, text));
        let key = dn::normalize(dn);
        if !state.entries.contains_key(&key) {
            return refuse(32, "");
        }
        let parent = match parent {
            Some(parent) => {
                if !self.implied(parent) && !state.entries.contains_key(&dn::normalize(parent)) {
                    return refuse(32, "the new parent doesn't exist");
                }
                Some(parent.to_owned())
            }
            None => dn::parent(dn).map(str::to_owned),
        };
        let new_dn = match &parent {
            Some(parent) => format!("{rdn},{parent}"),
            None => rdn.to_owned(),
        };
        dn::validate(&new_dn)?;
        if !dn::same(&new_dn, dn) && state.entries.contains_key(&dn::normalize(&new_dn)) {
            return refuse(68, "");
        }

        // The entry and everything below it move.
        let moved: Vec<String> = state
            .entries
            .values()
            .filter(|stored| dn::same(&stored.dn, dn) || dn::is_below(&stored.dn, dn))
            .map(|stored| stored.dn.clone())
            .collect();
        for old in moved {
            let mut stored = state
                .entries
                .remove(&dn::normalize(&old))
                .expect("listed above");
            if dn::same(&old, dn) {
                if let (Some((old_name, old_value)), Some((new_name, new_value))) =
                    (dn::rdn_parts(dn::rdn(dn)), dn::rdn_parts(rdn))
                {
                    stored
                        .attributes
                        .remove_values(old_name, &[old_value.into_bytes()]);
                    stored.attributes.push(new_name, new_value.into_bytes());
                }
                stored.dn = new_dn.clone();
            } else {
                // Keep the RDNs below the renamed entry, and put the new DN under them.
                let depth = dn::rdns(&old).len() - dn::rdns(dn).len();
                let mut parts: Vec<&str> = dn::rdns(&old).into_iter().take(depth).collect();
                parts.push(&new_dn);
                stored.dn = parts.join(",");
            }
            stored.modified = generalized_time();
            state.entries.insert(dn::normalize(&stored.dn), stored);
        }

        Ok(())
    }

    pub(crate) fn password_modify(
        &self,
        dn: &str,
        old: Option<&str>,
        new: &str,
    ) -> Result<(), Error> {
        let mut state = self.state();
        let operation = "change the password of";
        let Some(stored) = state.entries.get_mut(&dn::normalize(dn)) else {
            return Err(Error::operation(operation, dn, 32, ""));
        };
        if let Some(old) = old
            && !password_matches(stored, old)
        {
            return Err(Error::operation(
                operation,
                dn,
                53,
                "unwilling to verify old password",
            ));
        }

        stored
            .attributes
            .set("userPassword", vec![new.as_bytes().to_vec()]);
        stored.modified = generalized_time();
        Ok(())
    }

    pub(crate) fn bind(&self, dn: &str, password: &str) -> Result<(), BindFailure> {
        let mut state = self.state();
        let key = dn::normalize(dn);

        let result = if let Some(failure) = state.bind_failures.get(&key) {
            Err(failure.clone())
        } else if state.acting_as.contains(&key)
            || state
                .entries
                .get(&key)
                .is_some_and(|stored| password_matches(stored, password))
        {
            Ok(())
        } else {
            Err(BindFailure {
                code: 49,
                message: String::new(),
            })
        };

        state.binds.push((dn.to_owned(), result.is_ok()));
        result
    }
}

/// Whether the password is the entry's: a plain `userPassword` value, or the password set
/// through `unicodePwd`.
fn password_matches(stored: &Stored, password: &str) -> bool {
    stored.unicode_password.as_deref() == Some(password)
        || stored
            .attributes
            .get("userPassword")
            .is_some_and(|attribute| {
                attribute
                    .values
                    .iter()
                    .any(|value| value == password.as_bytes())
            })
}

/// A `groupOfNames` must keep a member.
fn group_lost_its_last_member(attributes: &Attributes) -> bool {
    let classes = attributes.get("objectClass");
    let is = |class: &str| {
        classes.is_some_and(|attribute| {
            attribute
                .values
                .iter()
                .any(|value| same_value(value, class.as_bytes()))
        })
    };

    (is("groupOfNames") && attributes.get("member").is_none())
        || (is("groupOfUniqueNames") && attributes.get("uniqueMember").is_none())
}

/// The entry must hold the value its RDN names.
fn check_naming(dn: &str, attributes: &Attributes) -> Result<(), String> {
    let Some((name, value)) = dn::rdn_parts(dn::rdn(dn)) else {
        return Ok(());
    };
    let present = attributes.get(name).is_some_and(|attribute| {
        attribute
            .values
            .iter()
            .any(|stored| same_value(stored, value.as_bytes()))
    });

    if present {
        Ok(())
    } else {
        Err(format!(
            "value of naming attribute '{name}' is not present in entry"
        ))
    }
}

/// Whether two values of an attribute are the same, as DNs for DN-valued attributes.
fn same_stored(attribute: &str, left: &[u8], right: &[u8]) -> bool {
    if DN_ATTRIBUTES.contains(&attribute.to_lowercase().as_str())
        && let (Ok(left), Ok(right)) = (std::str::from_utf8(left), std::str::from_utf8(right))
    {
        return dn::same(left, right);
    }

    same_value(left, right)
}

/// The values an entry has for an attribute, its virtual attributes included.
fn values_of(state: &State, stored: &Stored, attribute: &str) -> Vec<Vec<u8>> {
    match attribute.to_lowercase().as_str() {
        "entryuuid" => vec![stored.uuid.as_bytes().to_vec()],
        "objectguid" => uuid_bytes(&stored.uuid).into_iter().collect(),
        "entrydn" | "distinguishedname" => vec![stored.dn.as_bytes().to_vec()],
        "createtimestamp" => vec![stored.created.as_bytes().to_vec()],
        "modifytimestamp" => vec![stored.modified.as_bytes().to_vec()],
        "memberof" => groups_listing(state, &stored.dn)
            .into_iter()
            .map(String::into_bytes)
            .collect(),
        "objectclass" => {
            let mut classes: Vec<Vec<u8>> = stored
                .attributes
                .get("objectClass")
                .map(|attribute| attribute.values.clone())
                .unwrap_or_default();
            // Add the superclasses, as a server's objectClass matching does.
            let mut index = 0;
            while index < classes.len() {
                let class = String::from_utf8_lossy(&classes[index]).to_lowercase();
                for (child, parent) in SUPERCLASSES {
                    if child == class
                        && !classes
                            .iter()
                            .any(|known| same_value(known, parent.as_bytes()))
                    {
                        classes.push(parent.as_bytes().to_vec());
                    }
                }
                index += 1;
            }
            classes
        }
        _ => stored
            .attributes
            .get(attribute)
            .map(|attribute| attribute.values.clone())
            .unwrap_or_default(),
    }
}

/// The DNs of the entries that list `dn` as a member.
fn groups_listing(state: &State, dn: &str) -> Vec<String> {
    state
        .entries
        .values()
        .filter(|group| {
            ["member", "uniqueMember"].iter().any(|attribute| {
                group.attributes.get(attribute).is_some_and(|members| {
                    members.values.iter().any(|value| {
                        std::str::from_utf8(value).is_ok_and(|member| dn::same(member, dn))
                    })
                })
            })
        })
        .map(|group| group.dn.clone())
        .collect()
}

/// Whether `member` is in `group`, directly or through groups inside it.
fn in_chain(state: &State, member: &str, group: &str) -> bool {
    let mut seen = HashSet::new();
    let mut frontier = vec![member.to_owned()];

    while let Some(dn) = frontier.pop() {
        for parent in groups_listing(state, &dn) {
            if dn::same(&parent, group) {
                return true;
            }
            if seen.insert(dn::normalize(&parent)) {
                frontier.push(parent);
            }
        }
    }

    false
}

/// The 16 bytes of a UUID, for `objectGUID`.
fn uuid_bytes(uuid: &str) -> Option<Vec<u8>> {
    crate::model::guid_to_bytes(uuid)
}

/// Whether an entry matches a filter.
fn matches(state: &State, stored: &Stored, node: &Node) -> bool {
    let text = |value: &[u8]| String::from_utf8_lossy(value).to_lowercase();

    match node {
        Node::And(nodes) => nodes.iter().all(|node| matches(state, stored, node)),
        Node::Or(nodes) => nodes.iter().any(|node| matches(state, stored, node)),
        Node::Not(node) => !matches(state, stored, node),
        Node::Present(attribute) => !values_of(state, stored, attribute).is_empty(),
        Node::Equal(attribute, value) => values_of(state, stored, attribute)
            .iter()
            .any(|existing| same_stored(attribute, existing, value)),
        Node::Approximate(attribute, value) => values_of(state, stored, attribute)
            .iter()
            .any(|existing| same_value(existing, value)),
        Node::Substrings {
            attribute,
            initial,
            any,
            last,
        } => values_of(state, stored, attribute).iter().any(|existing| {
            let mut rest = text(existing);
            if let Some(initial) = initial {
                let initial = text(initial);
                if !rest.starts_with(&initial) {
                    return false;
                }
                rest = rest[initial.len()..].to_owned();
            }
            for part in any {
                let part = text(part);
                match rest.find(&part) {
                    Some(position) => rest = rest[position + part.len()..].to_owned(),
                    None => return false,
                }
            }
            last.as_ref().is_none_or(|last| rest.ends_with(&text(last)))
        }),
        Node::GreaterOrEqual(attribute, value) => values_of(state, stored, attribute)
            .iter()
            .any(|existing| compare(existing, value).is_ge()),
        Node::LessOrEqual(attribute, value) => values_of(state, stored, attribute)
            .iter()
            .any(|existing| compare(existing, value).is_le()),
        Node::Extensible {
            attribute,
            rule,
            value,
            ..
        } => {
            let Some(attribute) = attribute else {
                return false;
            };
            let number = |bytes: &[u8]| text(bytes).trim().parse::<i64>().ok();
            match rule.as_deref() {
                // Bitwise and, and bitwise or, of Active Directory.
                Some("1.2.840.113556.1.4.803") => values_of(state, stored, attribute).iter().any(|existing| {
                    matches!((number(existing), number(value)), (Some(flags), Some(mask)) if flags & mask == mask)
                }),
                Some("1.2.840.113556.1.4.804") => values_of(state, stored, attribute).iter().any(|existing| {
                    matches!((number(existing), number(value)), (Some(flags), Some(mask)) if flags & mask != 0)
                }),
                // Membership through nested groups, of Active Directory.
                Some("1.2.840.113556.1.4.1941") => {
                    let other = String::from_utf8_lossy(value);
                    match attribute.to_lowercase().as_str() {
                        "memberof" => in_chain(state, &stored.dn, &other),
                        "member" | "uniquemember" => in_chain(state, &other, &stored.dn),
                        _ => false,
                    }
                }
                None => values_of(state, stored, attribute)
                    .iter()
                    .any(|existing| same_value(existing, value)),
                Some(_) => false,
            }
        }
    }
}

/// Order two values: as numbers when both are, and as text in lower case otherwise.
fn compare(left: &[u8], right: &[u8]) -> std::cmp::Ordering {
    let left = String::from_utf8_lossy(left).to_lowercase();
    let right = String::from_utf8_lossy(right).to_lowercase();

    match (left.trim().parse::<i64>(), right.trim().parse::<i64>()) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        _ => left.cmp(&right),
    }
}

/// An entry with the attributes a search asked for.
fn project(state: &State, stored: &Stored, requested: &[String]) -> RawEntry {
    let mut attributes: Vec<(String, Vec<Vec<u8>>)> = Vec::new();
    let mut add = |name: &str, values: Vec<Vec<u8>>| {
        if !values.is_empty()
            && !attributes
                .iter()
                .any(|(existing, _)| existing.eq_ignore_ascii_case(name))
        {
            attributes.push((name.to_owned(), values));
        }
    };

    if requested.iter().any(|name| name == "1.1") {
        return RawEntry {
            dn: stored.dn.clone(),
            attributes: Vec::new(),
        };
    }
    let all_user = requested.is_empty() || requested.iter().any(|name| name == "*");
    let all_operational = requested.iter().any(|name| name == "+");

    if all_user {
        for attribute in stored.attributes.iter() {
            add(&attribute.name, attribute.values.clone());
        }
    }
    if all_operational {
        for name in [
            "entryUUID",
            "entryDN",
            "createTimestamp",
            "modifyTimestamp",
            "memberOf",
        ] {
            add(name, values_of(state, stored, name));
        }
    }
    for name in requested {
        if name != "*" && name != "+" {
            let spelled = stored
                .attributes
                .get(name)
                .map_or(name.as_str(), |attribute| attribute.name.as_str())
                .to_owned();
            add(&spelled, values_of(state, stored, name));
        }
    }

    RawEntry {
        dn: stored.dn.clone(),
        attributes,
    }
}

fn cookie_offset(cookie: &[u8]) -> usize {
    cookie
        .try_into()
        .map(u64::from_le_bytes)
        .map_or(0, |offset| usize::try_from(offset).unwrap_or(usize::MAX))
}

/// The time as LDAP's generalized time, such as `20261207143000Z`.
fn generalized_time() -> String {
    let now = if Context::current().is_some() {
        laravel::now().timestamp()
    } else {
        Timestamp::now()
    };

    now.strftime("%Y%m%d%H%M%SZ").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "dc=example,dc=com";

    fn directory() -> FakeDirectory {
        let directory = FakeDirectory::new(BASE);
        directory
            .add(
                "ou=People,dc=example,dc=com",
                vec![
                    (
                        "objectClass".to_owned(),
                        vec![b"organizationalUnit".to_vec()],
                    ),
                    ("ou".to_owned(), vec![b"People".to_vec()]),
                ],
            )
            .unwrap();
        for (uid, cn, number) in [
            ("jdoe", "John Doe", "1000"),
            ("asmith", "Anna Smith", "1001"),
        ] {
            directory
                .add(
                    &format!("uid={uid},ou=People,dc=example,dc=com"),
                    vec![
                        ("objectClass".to_owned(), vec![b"inetOrgPerson".to_vec()]),
                        ("uid".to_owned(), vec![uid.as_bytes().to_vec()]),
                        ("cn".to_owned(), vec![cn.as_bytes().to_vec()]),
                        ("uidNumber".to_owned(), vec![number.as_bytes().to_vec()]),
                        ("userPassword".to_owned(), vec![b"secret".to_vec()]),
                    ],
                )
                .unwrap();
        }
        directory
    }

    fn search(
        directory: &FakeDirectory,
        base: &str,
        scope: SearchScope,
        filter: &str,
    ) -> Vec<String> {
        let attributes = vec!["*".to_owned()];
        directory
            .search(&Search {
                base,
                scope,
                filter,
                attributes: &attributes,
                size_limit: None,
                page_size: None,
                cookie: Vec::new(),
            })
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.dn)
            .collect()
    }

    #[test]
    fn searches_follow_the_scope_and_the_filter() {
        let directory = directory();

        assert_eq!(
            search(
                &directory,
                BASE,
                SearchScope::Subtree,
                "(objectClass=person)"
            ),
            [
                "uid=asmith,ou=People,dc=example,dc=com",
                "uid=jdoe,ou=People,dc=example,dc=com"
            ]
        );
        assert_eq!(
            search(&directory, BASE, SearchScope::OneLevel, "(objectClass=*)"),
            ["ou=People,dc=example,dc=com"]
        );
        assert_eq!(
            search(
                &directory,
                "uid=jdoe,ou=People,dc=example,dc=com",
                SearchScope::Base,
                "(objectClass=*)"
            ),
            ["uid=jdoe,ou=People,dc=example,dc=com"]
        );
        assert_eq!(
            search(
                &directory,
                BASE,
                SearchScope::Subtree,
                "(&(cn=*doe)(uidNumber>=1000)(!(uid=asmith)))"
            ),
            ["uid=jdoe,ou=People,dc=example,dc=com"]
        );
        assert!(
            search(
                &directory,
                "ou=Nowhere,dc=example,dc=com",
                SearchScope::Subtree,
                "(objectClass=*)"
            )
            .is_empty()
        );
    }

    #[test]
    fn pages_follow_the_cookie() {
        let directory = directory();
        let attributes = vec!["1.1".to_owned()];
        let mut search = Search {
            base: BASE,
            scope: SearchScope::Subtree,
            filter: "(objectClass=*)",
            attributes: &attributes,
            size_limit: None,
            page_size: Some(2),
            cookie: Vec::new(),
        };

        let first = directory.search(&search).unwrap();
        assert_eq!(first.entries.len(), 2);
        assert!(first.entries[0].attributes.is_empty());

        search.cookie = first.cookie.unwrap();
        let second = directory.search(&search).unwrap();
        assert_eq!(second.entries.len(), 1);
        assert!(second.cookie.is_none());
    }

    #[test]
    fn writes_are_checked_as_a_server_checks_them() {
        let directory = directory();
        let person = |uid: &str| {
            vec![
                ("objectClass".to_owned(), vec![b"inetOrgPerson".to_vec()]),
                ("uid".to_owned(), vec![uid.as_bytes().to_vec()]),
            ]
        };

        let taken = directory.add("uid=jdoe,ou=People,dc=example,dc=com", person("jdoe"));
        assert_eq!(taken.unwrap_err().code(), Some(68));

        let orphan = directory.add("uid=x,ou=Nowhere,dc=example,dc=com", person("x"));
        assert_eq!(orphan.unwrap_err().code(), Some(32));

        // As OpenLDAP does, the value the RDN names is added.
        directory
            .add("uid=y,ou=People,dc=example,dc=com", person("z"))
            .unwrap();
        let named = directory
            .entry("uid=y,ou=People,dc=example,dc=com")
            .unwrap();
        assert!(
            named
                .attributes
                .iter()
                .any(|(name, values)| name == "uid" && values.len() == 2)
        );

        let parent = directory.delete("ou=People,dc=example,dc=com");
        assert_eq!(parent.unwrap_err().code(), Some(66));

        let missing = directory.modify(
            "uid=jdoe,ou=People,dc=example,dc=com",
            vec![Modification::Delete("mail".to_owned(), Vec::new())],
        );
        assert_eq!(missing.unwrap_err().code(), Some(16));
    }

    #[test]
    fn a_rename_moves_the_entry_and_its_name() {
        let directory = directory();
        directory
            .modify_dn("uid=jdoe,ou=People,dc=example,dc=com", "uid=johnd", None)
            .unwrap();

        let entry = directory
            .entry("uid=johnd,ou=People,dc=example,dc=com")
            .unwrap();
        let uid: Vec<&Vec<u8>> = entry
            .attributes
            .iter()
            .filter(|(name, _)| name == "uid")
            .flat_map(|(_, values)| values)
            .collect();
        assert_eq!(uid, [&b"johnd".to_vec()]);
        assert!(
            directory
                .entry("uid=jdoe,ou=People,dc=example,dc=com")
                .is_none()
        );

        directory
            .modify_dn("ou=People,dc=example,dc=com", "ou=Staff", None)
            .unwrap();
        assert!(
            directory
                .entry("uid=johnd,ou=Staff,dc=example,dc=com")
                .is_some()
        );
    }

    #[test]
    fn binds_check_the_password() {
        let directory = directory();
        let dn = "uid=jdoe,ou=People,dc=example,dc=com";

        assert!(directory.bind(dn, "secret").is_ok());
        assert_eq!(directory.bind(dn, "wrong").unwrap_err().code, 49);
        assert_eq!(
            directory
                .bind("uid=nobody,dc=example,dc=com", "secret")
                .unwrap_err()
                .code,
            49
        );

        directory.act_as("uid=asmith,ou=People,dc=example,dc=com");
        assert!(
            directory
                .bind("uid=asmith,ou=People,dc=example,dc=com", "anything")
                .is_ok()
        );

        assert_eq!(directory.binds().len(), 4);
    }

    #[test]
    fn member_of_and_nested_membership_are_worked_out() {
        let directory = directory();
        let group = |dn: &str, cn: &str, member: &str| {
            directory
                .add(
                    dn,
                    vec![
                        ("objectClass".to_owned(), vec![b"groupOfNames".to_vec()]),
                        ("cn".to_owned(), vec![cn.as_bytes().to_vec()]),
                        ("member".to_owned(), vec![member.as_bytes().to_vec()]),
                    ],
                )
                .unwrap();
        };
        group(
            "cn=devs,dc=example,dc=com",
            "devs",
            "uid=jdoe,ou=People,dc=example,dc=com",
        );
        group(
            "cn=staff,dc=example,dc=com",
            "staff",
            "cn=devs,dc=example,dc=com",
        );

        assert_eq!(
            search(
                &directory,
                BASE,
                SearchScope::Subtree,
                "(memberOf=cn=devs,dc=example,dc=com)"
            ),
            ["uid=jdoe,ou=People,dc=example,dc=com"]
        );
        // Only direct members, as the memberof overlay and Active Directory list them.
        assert_eq!(
            search(
                &directory,
                BASE,
                SearchScope::Subtree,
                "(memberOf=cn=staff,dc=example,dc=com)"
            ),
            ["cn=devs,dc=example,dc=com"]
        );
        assert_eq!(
            search(
                &directory,
                BASE,
                SearchScope::Subtree,
                "(memberOf:1.2.840.113556.1.4.1941:=cn=staff,dc=example,dc=com)"
            ),
            [
                "cn=devs,dc=example,dc=com",
                "uid=jdoe,ou=People,dc=example,dc=com"
            ]
        );

        let last = directory.modify(
            "cn=devs,dc=example,dc=com",
            vec![Modification::Delete("member".to_owned(), Vec::new())],
        );
        assert_eq!(last.unwrap_err().code(), Some(65));
    }
}
