//! Reading conditions, updates and projections against an item, as DynamoDB does.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::expr::{Cmp, Cond, DocPath, Operand, SetValue, Step, UpdateAction};
use super::number::Num;
use crate::value::{AttributeValue, Item};

/// The value at a path of the item, if there is one.
pub(crate) fn get<'i>(item: &'i Item, path: &DocPath) -> Option<&'i AttributeValue> {
    let mut steps = path.iter();
    let mut current = match steps.next()? {
        Step::Name(name) => item.get(name)?,
        Step::Index(_) => return None,
    };
    for step in steps {
        current = match (step, current) {
            (Step::Name(name), AttributeValue::M(map)) => map.get(name)?,
            (Step::Index(index), AttributeValue::L(list)) => list.get(*index)?,
            _ => return None,
        };
    }
    Some(current)
}

const INVALID_PATH: &str =
    "The document path provided in the update expression is invalid for update";

/// Set the value at a path. The path's parent must exist; a list index past the end appends.
pub(crate) fn set(item: &mut Item, path: &DocPath, value: AttributeValue) -> Result<(), String> {
    let Some((last, parents)) = path.split_last() else {
        return Err(INVALID_PATH.to_owned());
    };
    if parents.is_empty() {
        return match last {
            Step::Name(name) => {
                item.insert(name.clone(), value);
                Ok(())
            }
            Step::Index(_) => Err(INVALID_PATH.to_owned()),
        };
    }

    let parent = parent_mut(item, parents).ok_or_else(|| INVALID_PATH.to_owned())?;
    match (last, parent) {
        (Step::Name(name), AttributeValue::M(map)) => {
            map.insert(name.clone(), value);
            Ok(())
        }
        (Step::Index(index), AttributeValue::L(list)) => {
            if *index < list.len() {
                list[*index] = value;
            } else {
                list.push(value);
            }
            Ok(())
        }
        _ => Err(INVALID_PATH.to_owned()),
    }
}

/// Remove the value at a path. A path that leads nowhere changes nothing.
pub(crate) fn remove(item: &mut Item, path: &DocPath) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    if parents.is_empty() {
        if let Step::Name(name) = last {
            item.remove(name);
        }
        return;
    }
    match (last, parent_mut(item, parents)) {
        (Step::Name(name), Some(AttributeValue::M(map))) => {
            map.remove(name);
        }
        (Step::Index(index), Some(AttributeValue::L(list))) if *index < list.len() => {
            list.remove(*index);
        }
        _ => {}
    }
}

fn parent_mut<'i>(item: &'i mut Item, path: &[Step]) -> Option<&'i mut AttributeValue> {
    let mut steps = path.iter();
    let mut current = match steps.next()? {
        Step::Name(name) => item.get_mut(name)?,
        Step::Index(_) => return None,
    };
    for step in steps {
        current = match (step, current) {
            (Step::Name(name), AttributeValue::M(map)) => map.get_mut(name)?,
            (Step::Index(index), AttributeValue::L(list)) => list.get_mut(*index)?,
            _ => return None,
        };
    }
    Some(current)
}

/// The type name DynamoDB gives a value.
pub(crate) fn type_name(value: &AttributeValue) -> &'static str {
    match value {
        AttributeValue::S(_) => "S",
        AttributeValue::N(_) => "N",
        AttributeValue::B(_) => "B",
        AttributeValue::Bool(_) => "BOOL",
        AttributeValue::Null(_) => "NULL",
        AttributeValue::M(_) => "M",
        AttributeValue::L(_) => "L",
        AttributeValue::Ss(_) => "SS",
        AttributeValue::Ns(_) => "NS",
        AttributeValue::Bs(_) => "BS",
    }
}

fn number(text: &str) -> Option<Num> {
    Num::parse(text)
}

/// Whether two values are equal as DynamoDB compares them: numbers by value, sets in any
/// order.
pub(crate) fn equal(left: &AttributeValue, right: &AttributeValue) -> bool {
    match (left, right) {
        (AttributeValue::N(a), AttributeValue::N(b)) => {
            number(a).zip(number(b)).is_some_and(|(a, b)| a == b)
        }
        (AttributeValue::Ns(a), AttributeValue::Ns(b)) => {
            a.len() == b.len()
                && a.iter().all(|x| {
                    b.iter()
                        .any(|y| number(x).is_some() && number(x) == number(y))
                })
        }
        (AttributeValue::Ss(a), AttributeValue::Ss(b)) => {
            a.len() == b.len() && a.iter().all(|x| b.contains(x))
        }
        (AttributeValue::Bs(a), AttributeValue::Bs(b)) => {
            a.len() == b.len() && a.iter().all(|x| b.contains(x))
        }
        (AttributeValue::L(a), AttributeValue::L(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal(x, y))
        }
        (AttributeValue::M(a), AttributeValue::M(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| equal(x, y)))
        }
        _ => left == right,
    }
}

/// The order of two scalars of the same type: numbers by value, strings and binary by bytes.
pub(crate) fn order(left: &AttributeValue, right: &AttributeValue) -> Option<Ordering> {
    match (left, right) {
        (AttributeValue::N(a), AttributeValue::N(b)) => Some(number(a)?.cmp(&number(b)?)),
        (AttributeValue::S(a), AttributeValue::S(b)) => Some(a.as_bytes().cmp(b.as_bytes())),
        (AttributeValue::B(a), AttributeValue::B(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

/// The size `size()` reports.
fn size(value: &AttributeValue) -> Option<u64> {
    let count = match value {
        AttributeValue::S(text) => text.len(),
        AttributeValue::B(bytes) => bytes.len(),
        AttributeValue::Ss(set) => set.len(),
        AttributeValue::Ns(set) => set.len(),
        AttributeValue::Bs(set) => set.len(),
        AttributeValue::L(list) => list.len(),
        AttributeValue::M(map) => map.len(),
        _ => return None,
    };
    u64::try_from(count).ok()
}

fn operand(item: &Item, operand: &Operand) -> Option<AttributeValue> {
    match operand {
        Operand::Path(path) => get(item, path).cloned(),
        Operand::Value(value) => Some(value.clone()),
        Operand::Size(path) => get(item, path)
            .and_then(size)
            .map(|size| AttributeValue::N(size.to_string())),
    }
}

fn compare(left: Option<&AttributeValue>, comparator: Cmp, right: Option<&AttributeValue>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        // A comparison with something missing holds only for "not equal".
        return comparator == Cmp::Ne && (left.is_some() || right.is_some());
    };
    match comparator {
        Cmp::Eq => equal(left, right),
        Cmp::Ne => !equal(left, right),
        Cmp::Lt => order(left, right) == Some(Ordering::Less),
        Cmp::Le => matches!(order(left, right), Some(Ordering::Less | Ordering::Equal)),
        Cmp::Gt => order(left, right) == Some(Ordering::Greater),
        Cmp::Ge => matches!(
            order(left, right),
            Some(Ordering::Greater | Ordering::Equal)
        ),
    }
}

/// Whether the item meets the condition. A missing item is an empty one.
pub(crate) fn holds(item: &Item, condition: &Cond) -> bool {
    match condition {
        Cond::Compare(left, comparator, right) => compare(
            operand(item, left).as_ref(),
            *comparator,
            operand(item, right).as_ref(),
        ),
        Cond::Between(value, low, high) => {
            let (Some(value), Some(low), Some(high)) = (
                operand(item, value),
                operand(item, low),
                operand(item, high),
            ) else {
                return false;
            };
            matches!(
                order(&value, &low),
                Some(Ordering::Greater | Ordering::Equal)
            ) && matches!(order(&value, &high), Some(Ordering::Less | Ordering::Equal))
        }
        Cond::In(value, list) => operand(item, value).is_some_and(|value| {
            list.iter()
                .filter_map(|candidate| operand(item, candidate))
                .any(|candidate| equal(&value, &candidate))
        }),
        Cond::Exists(path) => get(item, path).is_some(),
        Cond::NotExists(path) => get(item, path).is_none(),
        Cond::Type(path, kind) => match (get(item, path), operand(item, kind)) {
            (Some(value), Some(AttributeValue::S(kind))) => type_name(value) == kind,
            _ => false,
        },
        Cond::BeginsWith(value, prefix) => match (operand(item, value), operand(item, prefix)) {
            (Some(AttributeValue::S(text)), Some(AttributeValue::S(prefix))) => {
                text.starts_with(&prefix)
            }
            (Some(AttributeValue::B(bytes)), Some(AttributeValue::B(prefix))) => {
                bytes.starts_with(&prefix)
            }
            _ => false,
        },
        Cond::Contains(value, needle) => match (operand(item, value), operand(item, needle)) {
            (Some(AttributeValue::S(text)), Some(AttributeValue::S(needle))) => {
                text.contains(&needle)
            }
            (Some(AttributeValue::B(bytes)), Some(AttributeValue::B(needle))) => {
                needle.is_empty()
                    || bytes
                        .windows(needle.len())
                        .any(|window| window == needle.as_slice())
            }
            (Some(AttributeValue::Ss(set)), Some(AttributeValue::S(needle))) => {
                set.contains(&needle)
            }
            (Some(AttributeValue::Ns(set)), Some(needle @ AttributeValue::N(_))) => set
                .iter()
                .any(|member| equal(&AttributeValue::N(member.clone()), &needle)),
            (Some(AttributeValue::Bs(set)), Some(AttributeValue::B(needle))) => {
                set.contains(&needle)
            }
            (Some(AttributeValue::L(list)), Some(needle)) => {
                list.iter().any(|member| equal(member, &needle))
            }
            _ => false,
        },
        Cond::And(left, right) => holds(item, left) && holds(item, right),
        Cond::Or(left, right) => holds(item, left) || holds(item, right),
        Cond::Not(inner) => !holds(item, inner),
    }
}

const WRONG_TYPE: &str = "An operand in the update expression has an incorrect data type";

fn set_value(old: &Item, value: &SetValue) -> Result<AttributeValue, String> {
    match value {
        SetValue::Path(path) => get(old, path).cloned().ok_or_else(|| {
            "The provided expression refers to an attribute that does not exist in the item"
                .to_owned()
        }),
        SetValue::Value(value) => Ok(value.clone()),
        SetValue::IfNotExists(path, fallback) => match get(old, path) {
            Some(value) => Ok(value.clone()),
            None => set_value(old, fallback),
        },
        SetValue::ListAppend(first, second) => {
            match (set_value(old, first)?, set_value(old, second)?) {
                (AttributeValue::L(mut first), AttributeValue::L(second)) => {
                    first.extend(second);
                    Ok(AttributeValue::L(first))
                }
                _ => Err(WRONG_TYPE.to_owned()),
            }
        }
        SetValue::Plus(left, right) | SetValue::Minus(left, right) => {
            let (AttributeValue::N(left), AttributeValue::N(right)) =
                (set_value(old, left)?, set_value(old, right)?)
            else {
                return Err(WRONG_TYPE.to_owned());
            };
            let (Some(left), Some(right)) = (number(&left), number(&right)) else {
                return Err(WRONG_TYPE.to_owned());
            };
            let right = if matches!(value, SetValue::Minus(..)) {
                right.negate()
            } else {
                right
            };
            left.add(right)
                .map(|sum| AttributeValue::N(sum.to_string()))
                .ok_or_else(|| "Number overflow. Attempting to store a number with magnitude larger than supported range".to_owned())
        }
    }
}

/// Apply an update's actions. Every value is read from the item as it was before the update.
pub(crate) fn apply(
    old: &Item,
    item: &mut Item,
    actions: &[UpdateAction],
) -> Result<Vec<String>, String> {
    let mut values = Vec::with_capacity(actions.len());
    for action in actions {
        values.push(match action {
            UpdateAction::Set(_, value) => Some(set_value(old, value)?),
            _ => None,
        });
    }

    let mut touched = Vec::new();
    for (action, value) in actions.iter().zip(values) {
        let path = match action {
            UpdateAction::Set(path, _)
            | UpdateAction::Remove(path)
            | UpdateAction::Add(path, _)
            | UpdateAction::Delete(path, _) => path,
        };
        if let Some(Step::Name(name)) = path.first()
            && !touched.contains(name)
        {
            touched.push(name.clone());
        }

        match action {
            UpdateAction::Set(path, _) => set(item, path, value.expect("SET has a value"))?,
            UpdateAction::Remove(path) => remove(item, path),
            UpdateAction::Add(path, amount) => {
                let current = get(item, path).cloned();
                let next = match (current, amount) {
                    (
                        None,
                        AttributeValue::N(_)
                        | AttributeValue::Ss(_)
                        | AttributeValue::Ns(_)
                        | AttributeValue::Bs(_),
                    ) => amount.clone(),
                    (Some(AttributeValue::N(current)), AttributeValue::N(amount)) => {
                        let sum = number(&current)
                            .zip(number(amount))
                            .and_then(|(current, amount)| current.add(amount))
                            .ok_or_else(|| WRONG_TYPE.to_owned())?;
                        AttributeValue::N(sum.to_string())
                    }
                    (Some(AttributeValue::Ss(mut set)), AttributeValue::Ss(more)) => {
                        for value in more {
                            if !set.contains(value) {
                                set.push(value.clone());
                            }
                        }
                        AttributeValue::Ss(set)
                    }
                    (Some(AttributeValue::Ns(mut set)), AttributeValue::Ns(more)) => {
                        for value in more {
                            let present = set.iter().any(|member| {
                                equal(
                                    &AttributeValue::N(member.clone()),
                                    &AttributeValue::N(value.clone()),
                                )
                            });
                            if !present {
                                set.push(value.clone());
                            }
                        }
                        AttributeValue::Ns(set)
                    }
                    (Some(AttributeValue::Bs(mut set)), AttributeValue::Bs(more)) => {
                        for value in more {
                            if !set.contains(value) {
                                set.push(value.clone());
                            }
                        }
                        AttributeValue::Bs(set)
                    }
                    _ => return Err(WRONG_TYPE.to_owned()),
                };
                set(item, path, next)?;
            }
            UpdateAction::Delete(path, elements) => {
                let current = get(item, path).cloned();
                let next = match (current, elements) {
                    (
                        None,
                        AttributeValue::Ss(_) | AttributeValue::Ns(_) | AttributeValue::Bs(_),
                    ) => None,
                    (Some(AttributeValue::Ss(set)), AttributeValue::Ss(gone)) => {
                        Some(AttributeValue::Ss(
                            set.into_iter()
                                .filter(|value| !gone.contains(value))
                                .collect(),
                        ))
                    }
                    (Some(AttributeValue::Ns(set)), AttributeValue::Ns(gone)) => {
                        Some(AttributeValue::Ns(
                            set.into_iter()
                                .filter(|value| {
                                    !gone.iter().any(|gone| {
                                        equal(
                                            &AttributeValue::N(gone.clone()),
                                            &AttributeValue::N(value.clone()),
                                        )
                                    })
                                })
                                .collect(),
                        ))
                    }
                    (Some(AttributeValue::Bs(set)), AttributeValue::Bs(gone)) => {
                        Some(AttributeValue::Bs(
                            set.into_iter()
                                .filter(|value| !gone.contains(value))
                                .collect(),
                        ))
                    }
                    _ => return Err(WRONG_TYPE.to_owned()),
                };
                match next {
                    Some(value) if is_empty_set(&value) => remove(item, path),
                    Some(value) => set(item, path, value)?,
                    None => {}
                }
            }
        }
    }

    Ok(touched)
}

fn is_empty_set(value: &AttributeValue) -> bool {
    match value {
        AttributeValue::Ss(set) => set.is_empty(),
        AttributeValue::Ns(set) => set.is_empty(),
        AttributeValue::Bs(set) => set.is_empty(),
        _ => false,
    }
}

/// Only the attributes at these paths, nested as the item has them.
pub(crate) fn project(item: &Item, paths: &[DocPath]) -> Item {
    let mut projected = Item::default();
    for path in paths {
        let Some(value) = get(item, path) else {
            continue;
        };
        // Build the path's parents: maps as maps, and a list element as a list of the elements
        // asked for, in order.
        let mut target: &mut HashMap<String, AttributeValue> = projected.inner_mut();
        let mut steps = path.iter().peekable();
        while let Some(step) = steps.next() {
            let Step::Name(name) = step else {
                break;
            };
            match steps.peek() {
                None => {
                    target.insert(name.clone(), value.clone());
                    break;
                }
                Some(Step::Name(_)) => {
                    let entry = target
                        .entry(name.clone())
                        .or_insert_with(|| AttributeValue::M(HashMap::new()));
                    let AttributeValue::M(map) = entry else {
                        break;
                    };
                    target = map;
                }
                Some(Step::Index(_)) => {
                    // A list element: keep it in a list of its own.
                    let entry = target
                        .entry(name.clone())
                        .or_insert_with(|| AttributeValue::L(Vec::new()));
                    if let AttributeValue::L(list) = entry {
                        list.push(value.clone());
                    }
                    break;
                }
            }
        }
    }
    projected
}

/// The size DynamoDB counts for an item: names and values, close to its own reckoning.
pub(crate) fn item_size(item: &Item) -> usize {
    item.iter()
        .map(|(name, value)| name.len() + value_size(value))
        .sum()
}

fn value_size(value: &AttributeValue) -> usize {
    match value {
        AttributeValue::S(text) => text.len(),
        AttributeValue::N(number) => {
            let digits = number.chars().filter(char::is_ascii_digit).count();
            1 + digits.div_ceil(2)
        }
        AttributeValue::B(bytes) => bytes.len(),
        AttributeValue::Bool(_) | AttributeValue::Null(_) => 1,
        AttributeValue::Ss(set) => set.iter().map(String::len).sum(),
        AttributeValue::Ns(set) => set.iter().map(|n| 1 + n.len().div_ceil(2)).sum(),
        AttributeValue::Bs(set) => set.iter().map(Vec::len).sum(),
        AttributeValue::L(list) => {
            3 + list
                .iter()
                .map(|value| 1 + value_size(value))
                .sum::<usize>()
        }
        AttributeValue::M(map) => {
            3 + map
                .iter()
                .map(|(name, value)| 1 + name.len() + value_size(value))
                .sum::<usize>()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> AttributeValue {
        AttributeValue::S(text.to_owned())
    }

    fn n(text: &str) -> AttributeValue {
        AttributeValue::N(text.to_owned())
    }

    fn path(names: &[&str]) -> DocPath {
        names
            .iter()
            .map(|name| Step::Name((*name).to_owned()))
            .collect()
    }

    #[test]
    fn numbers_and_sets_are_equal_by_value() {
        assert!(equal(&n("1.50"), &n("1.5")));
        assert!(equal(
            &AttributeValue::Ss(vec!["a".into(), "b".into()]),
            &AttributeValue::Ss(vec!["b".into(), "a".into()])
        ));
        assert!(!equal(&s("1"), &n("1")));
        assert_eq!(order(&n("9"), &n("10")), Some(Ordering::Less));
        assert_eq!(order(&s("9"), &s("10")), Some(Ordering::Greater));
        assert_eq!(order(&s("9"), &n("10")), None);
    }

    #[test]
    fn a_missing_attribute_only_differs() {
        let item = Item::default();
        let missing = Operand::Path(path(&["status"]));

        assert!(holds(
            &item,
            &Cond::Compare(missing.clone(), Cmp::Ne, Operand::Value(s("paid")))
        ));
        assert!(!holds(
            &item,
            &Cond::Compare(missing.clone(), Cmp::Eq, Operand::Value(s("paid")))
        ));
        assert!(!holds(
            &item,
            &Cond::Compare(missing, Cmp::Lt, Operand::Value(s("paid")))
        ));
    }

    #[test]
    fn nested_paths_are_set_and_removed() {
        let mut item = Item::default();
        item.insert("map".into(), AttributeValue::M(HashMap::new()));
        item.insert("list".into(), AttributeValue::L(vec![s("a"), s("b")]));

        set(&mut item, &path(&["map", "inner"]), s("x")).unwrap();
        assert_eq!(get(&item, &path(&["map", "inner"])), Some(&s("x")));
        assert!(set(&mut item, &path(&["missing", "inner"]), s("x")).is_err());

        let mut second = path(&["list"]);
        second.push(Step::Index(9));
        set(&mut item, &second, s("c")).unwrap();
        let mut first = path(&["list"]);
        first.push(Step::Index(0));
        remove(&mut item, &first);
        assert_eq!(item["list"], AttributeValue::L(vec![s("b"), s("c")]));
    }

    #[test]
    fn projections_keep_the_nesting() {
        let mut item = Item::default();
        item.insert("id".into(), s("1"));
        item.insert(
            "map".into(),
            AttributeValue::M(HashMap::from([
                ("a".to_owned(), s("x")),
                ("b".to_owned(), s("y")),
            ])),
        );

        let projected = project(&item, &[path(&["map", "a"]), path(&["missing"])]);
        assert_eq!(
            projected["map"],
            AttributeValue::M(HashMap::from([("a".to_owned(), s("x"))]))
        );
        assert_eq!(projected.len(), 1);
    }
}
