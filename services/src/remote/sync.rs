//! Variables synced between your computers: what is kept of each synced value, and how two computers' copies are
//! merged. Everything here is plain data and functions, with no app around it; `variable_sync.rs` keeps the store,
//! reads and applies the app's values, and passes entries between computers.
//!
//! Each synced value is an `Entry`, known by its `Key` (the scope, `global` or the project's sync id; the project
//! environment; the variable's name). Its `clock` counts the changes each computer made to it (a version vector), so
//! two copies can be compared: one that saw everything the other did replaces it, and two that each changed since
//! they last met are concurrent, which keeps both values (`others`) until someone chooses which to keep (`resolve`).
//! A value cleared or deleted is kept as an entry with no value (a tombstone), so the clearing reaches the others too.
//!
//! Every computer keeps the entries it has, synced on it or not, so it can pass them on to a computer that missed
//! them.

use crate::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// How many changes each computer (by its sync id) made to a value.
pub(crate) type Clock = BTreeMap<String, u64>;

/// The scope of global variables. A project's scope is its sync id.
pub(crate) const GLOBAL: &str = "global";

/// How two clocks compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    Same,
    /// The first saw less than the second.
    Before,
    /// The first saw more than the second.
    After,
    /// Each saw a change the other didn't.
    Concurrent,
}

pub(crate) fn order(a: &Clock, b: &Clock) -> Order {
    let (mut less, mut more) = (false, false);
    for key in a.keys().chain(b.keys()) {
        let (x, y) = (a.get(key).copied().unwrap_or(0), b.get(key).copied().unwrap_or(0));
        less |= x < y;
        more |= x > y;
    }
    match (less, more) {
        (false, false) => Order::Same,
        (true, false) => Order::Before,
        (false, true) => Order::After,
        (true, true) => Order::Concurrent,
    }
}

/// The clock that saw everything both did.
pub(crate) fn joined(a: &Clock, b: &Clock) -> Clock {
    let mut out = a.clone();
    for (key, count) in b {
        let at = out.entry(key.clone()).or_default();
        *at = (*at).max(*count);
    }
    out
}

/// Which value an entry is: its scope (`GLOBAL` or a project's sync id), the project environment (empty for global
/// variables and the git tokens, which belong to no environment), and the variable's name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Key {
    pub scope: String,
    #[serde(default)]
    pub env: String,
    pub name: String,
}

impl Key {
    pub(crate) fn new(scope: &str, env: &str, name: &str) -> Key {
        Key { scope: scope.into(), env: env.into(), name: name.into() }
    }
}

/// One value as a computer set it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Version {
    /// None when it was cleared or deleted.
    pub value: Option<String>,
    /// The variable's type where it was set (`text`, `secret`, ...), for a computer that doesn't define it yet.
    #[serde(default)]
    pub kind: String,
    /// Whether the variable itself was deleted there, rather than only its value cleared.
    #[serde(default)]
    pub deleted: bool,
    /// When, in milliseconds since 1970 by that computer's clock: only shown, never compared.
    pub at: u64,
    /// The computer's sync id, and its name then.
    pub by: String,
    #[serde(default)]
    pub by_name: String,
}

/// A synced value: its version, how many changes each computer made to it, and the values it conflicts with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub key: Key,
    pub clock: Clock,
    pub current: Version,
    /// Values set on other computers at the same time as `current`, kept until someone chooses one.
    #[serde(default)]
    pub others: Vec<Version>,
}

/// This computer, as its changes name it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Me {
    pub id: String,
    pub name: String,
}

impl Me {
    fn version(&self, value: Option<String>, kind: &str, deleted: bool, now: u64) -> Version {
        Version { value, kind: kind.into(), deleted, at: now, by: self.id.clone(), by_name: self.name.clone() }
    }
}

/// Counts one more change by this computer in `clock`. Clocks come from other computers too, so a count is never
/// taken past the most there is: one sent at the most would otherwise overflow, which panics or starts again at 0.
fn count_change(clock: &mut Clock, me: &Me) {
    let count = clock.entry(me.id.clone()).or_default();
    *count = count.saturating_add(1);
}

/// `candidates` without `current`'s value and without repeats, each value once.
fn alternatives(current: &Version, candidates: impl IntoIterator<Item = Version>) -> Vec<Version> {
    let mut out: Vec<Version> = Vec::new();
    for version in candidates {
        if version.value == current.value || out.iter().any(|kept| kept.value == version.value) {
            continue;
        }
        out.push(version);
    }
    out
}

/// What this computer's copy becomes once `incoming` arrived: None when it already has everything `incoming` says.
pub(crate) fn merge(local: Option<&Entry>, incoming: &Entry) -> Option<Entry> {
    let Some(local) = local else {
        return Some(incoming.clone());
    };
    match order(&local.clock, &incoming.clock) {
        Order::Before => Some(incoming.clone()),
        Order::After => None,
        // The same changes, though each computer may show a conflict's values the other way round.
        Order::Same | Order::Concurrent => {
            let mut candidates = local.others.clone();
            candidates.push(incoming.current.clone());
            candidates.extend(incoming.others.iter().cloned());
            let merged = Entry {
                key: local.key.clone(),
                clock: joined(&local.clock, &incoming.clock),
                current: local.current.clone(),
                others: alternatives(&local.current, candidates),
            };
            (merged != *local).then_some(merged)
        }
    }
}

/// A change made on this computer: it follows everything `entry` saw, and settles any conflict.
pub(crate) fn local_change(
    entry: Option<&Entry>,
    key: &Key,
    value: Option<String>,
    kind: &str,
    deleted: bool,
    me: &Me,
    now: u64,
) -> Entry {
    let mut clock = entry.map(|entry| entry.clock.clone()).unwrap_or_default();
    count_change(&mut clock, me);
    Entry { key: key.clone(), clock, current: me.version(value, kind, deleted, now), others: Vec::new() }
}

/// A value this computer had before the variable was synced here, differing from the one the others have: both are
/// kept, this computer's shown first, and everyone is asked which to keep.
fn joined_with_conflict(entry: &Entry, value: Option<String>, kind: &str, me: &Me, now: u64) -> Entry {
    let mut clock = entry.clock.clone();
    count_change(&mut clock, me);
    let current = me.version(value, kind, false, now);
    let mut candidates = vec![entry.current.clone()];
    candidates.extend(entry.others.iter().cloned());
    let others = alternatives(&current, candidates);
    Entry { key: entry.key.clone(), clock, current, others }
}

/// Keeps one of a conflict's values: 0 is `current`, then each of `others`. The choice is a change made here, which
/// follows every value it chose between, so it settles the conflict on every computer it reaches.
pub(crate) fn resolve(entry: &Entry, choice: usize, me: &Me, now: u64) -> Option<Entry> {
    let chosen = if choice == 0 { entry.current.clone() } else { entry.others.get(choice - 1)?.clone() };
    Some(local_change(Some(entry), &entry.key, chosen.value, &chosen.kind, chosen.deleted, me, now))
}

/// A synced variable's value as it is here now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalValue {
    pub key: Key,
    /// None when it has no value (an empty one counts as none).
    pub value: Option<String>,
    pub kind: String,
    /// Whether the variable is defined in its scope here.
    pub defined: bool,
}

/// Why the values are compared with what's kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// A screen just changed this computer's values: a value that differs from the one last applied was changed
    /// here.
    Edited,
    /// The values were read again (the app started, a project opened, entries arrived): what's kept wins, so values
    /// lost here, such as a file moved aside, come back rather than being cleared everywhere.
    Apply,
}

/// What `reconcile` found.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Reconciled {
    /// Values to set here (from another computer's change), as their versions.
    pub apply: Vec<(Key, Version)>,
    /// Keys whose entries changed here, to pass on.
    pub changed: Vec<Key>,
}

/// Compares this computer's synced values (`local`) with the entries kept, and `applied`, the value each had when
/// last applied or changed here. Changes made here become entries, and entries that differ from the values here are
/// to be applied.
pub(crate) fn reconcile(
    entries: &mut BTreeMap<Key, Entry>,
    applied: &mut BTreeMap<Key, Option<String>>,
    local: &[LocalValue],
    mode: Mode,
    me: &Me,
    now: u64,
) -> Reconciled {
    let mut out = Reconciled::default();
    for item in local {
        let key = &item.key;
        let entry = entries.get(key).cloned();
        let before = applied.get(key).cloned();
        let changed_here = mode == Mode::Edited && before.as_ref().is_some_and(|before| *before != item.value);
        let deleted = !item.defined && item.value.is_none();
        match (before, entry) {
            // Changed here since it was last applied.
            (Some(_), entry) if changed_here => {
                entries.insert(key.clone(), local_change(entry.as_ref(), key, item.value.clone(), &item.kind, deleted, me, now));
                applied.insert(key.clone(), item.value.clone());
                out.changed.push(key.clone());
            }
            (_, Some(entry)) if entry.current.value == item.value => {
                applied.insert(key.clone(), item.value.clone());
            }
            // What's kept differs: applied here, unless this computer is joining with a value of its own.
            (Some(_), Some(entry)) => {
                applied.insert(key.clone(), entry.current.value.clone());
                out.apply.push((key.clone(), entry.current));
            }
            (None, Some(entry)) if item.value.is_none() => {
                applied.insert(key.clone(), entry.current.value.clone());
                out.apply.push((key.clone(), entry.current));
            }
            (None, Some(entry)) => {
                entries.insert(key.clone(), joined_with_conflict(&entry, item.value.clone(), &item.kind, me, now));
                applied.insert(key.clone(), item.value.clone());
                out.changed.push(key.clone());
            }
            // Nothing kept yet: a value here starts the entry.
            (_, None) => {
                if item.value.is_some() {
                    entries.insert(key.clone(), local_change(None, key, item.value.clone(), &item.kind, false, me, now));
                    out.changed.push(key.clone());
                }
                applied.insert(key.clone(), item.value.clone());
            }
        }
    }
    out
}

/// Merges entries another computer sent. Returns the keys that changed here.
pub(crate) fn merge_all(entries: &mut BTreeMap<Key, Entry>, incoming: &[Entry]) -> Vec<Key> {
    let mut changed = Vec::new();
    for entry in incoming {
        if let Some(merged) = merge(entries.get(&entry.key), entry) {
            entries.insert(entry.key.clone(), merged);
            changed.push(entry.key.clone());
        }
    }
    changed
}

/// The entries kept here that the other computer, which sent `theirs`, lacks or has otherwise.
pub(crate) fn missing_from(entries: &BTreeMap<Key, Entry>, theirs: &[Entry]) -> Vec<Entry> {
    let theirs: BTreeMap<&Key, &Entry> = theirs.iter().map(|entry| (&entry.key, entry)).collect();
    entries
        .values()
        .filter(|entry| theirs.get(&entry.key).is_none_or(|their| *their != *entry))
        .cloned()
        .collect()
}

/// A computer approved for sync: known by its public key, as Remote Connections knows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Computer {
    pub key: String,
    pub name: String,
    /// When it was approved here.
    pub added: u64,
    #[serde(default)]
    pub last_synced: Option<u64>,
}

/// A computer removed from sync, and when. Removals pass between computers, so one removed on any of them gets no
/// more changes from the others either.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Removal {
    pub key: String,
    pub at: u64,
}

/// How far ahead of this computer's clock (milliseconds) a removal sent by another computer may be dated. Computers'
/// clocks differ, but by far less than this; one dated further ahead is no computer's real removal, and is left out:
/// kept, it could never be overtaken by approving the computer again (one dated at the most a time can be blocked it
/// for good).
pub(crate) const REMOVAL_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;

/// Whether a removal's date could be a real one, at `now` on this computer's clock (`REMOVAL_AHEAD_MS`).
pub(crate) fn dated_possibly(removal: &Removal, now: u64) -> bool {
    removal.at <= now.saturating_add(REMOVAL_AHEAD_MS)
}

/// Takes in removals another computer sent, at `now` on this computer's clock: each computer approved here before it
/// was removed there is removed here too. One approved again since keeps syncing, and a removal dated further ahead
/// than any clock could be is left out (`dated_possibly`). Returns whether anything changed.
pub(crate) fn apply_removals(computers: &mut Vec<Computer>, removed: &mut Vec<Removal>, incoming: &[Removal], now: u64) -> bool {
    let mut changed = false;
    for removal in incoming.iter().filter(|removal| dated_possibly(removal, now)) {
        match removed.iter_mut().find(|kept| kept.key == removal.key) {
            Some(kept) if kept.at >= removal.at => {}
            Some(kept) => {
                kept.at = removal.at;
                changed = true;
            }
            None => {
                removed.push(removal.clone());
                changed = true;
            }
        }
        let before = computers.len();
        computers.retain(|computer| computer.key != removal.key || computer.added > removal.at);
        changed |= computers.len() != before;
    }
    changed
}

/// Which variables of a scope are synced on this computer: every one (`all`) but those left out (`off`), or only the
/// ones switched on (`on`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScopeSync {
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub on: BTreeSet<String>,
    #[serde(default)]
    pub off: BTreeSet<String>,
}

impl ScopeSync {
    pub(crate) fn synced(&self, name: &str) -> bool {
        if self.all { !self.off.contains(name) } else { self.on.contains(name) }
    }

    /// Switches one variable on or off.
    pub(crate) fn set(&mut self, name: &str, on: bool) {
        match (self.all, on) {
            (true, true) => {
                self.off.remove(name);
            }
            (true, false) => {
                self.off.insert(name.into());
            }
            (false, true) => {
                self.on.insert(name.into());
            }
            (false, false) => {
                self.on.remove(name);
            }
        }
    }

    /// Switches the whole scope on, with none left out, or off, with none on.
    pub(crate) fn set_all(&mut self, all: bool) {
        self.all = all;
        self.on.clear();
        self.off.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.all && self.on.is_empty()
    }

    /// The variables synced here: those defined (`defined`) or known from other computers (`kept`) when the whole
    /// scope is, else the ones switched on, defined here or not (so deleting one syncs its deletion).
    pub(crate) fn names<'a>(&self, defined: impl IntoIterator<Item = &'a str>, kept: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
        if !self.all {
            return self.on.clone();
        }
        defined.into_iter().chain(kept).filter(|name| !self.off.contains(*name)).map(String::from).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(id: &str) -> Me {
        Me { id: id.into(), name: id.to_uppercase() }
    }

    fn clock(pairs: &[(&str, u64)]) -> Clock {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn key(name: &str) -> Key {
        Key::new(GLOBAL, "", name)
    }

    fn local(name: &str, value: Option<&str>) -> LocalValue {
        LocalValue { key: key(name), value: value.map(String::from), kind: "secret".into(), defined: true }
    }

    /// A count another computer sent at the most there is doesn't overflow when a change is made here (it panicked,
    /// with the sync store locked).
    #[test]
    fn a_change_after_a_count_at_the_most_there_is_never_overflows() {
        let sent = Entry {
            key: key("token"),
            clock: clock(&[("a", u64::MAX)]),
            current: me("b").version(Some("theirs".into()), "secret", false, 1),
            others: vec![me("c").version(Some("other".into()), "secret", false, 1)],
        };
        let changed = local_change(Some(&sent), &key("token"), Some("mine".into()), "secret", false, &me("a"), 2);
        assert_eq!(changed.clock["a"], u64::MAX);
        assert_eq!(changed.current.value.as_deref(), Some("mine"));
        assert_eq!(resolve(&sent, 1, &me("a"), 3).unwrap().current.value.as_deref(), Some("other"));
        assert_eq!(joined_with_conflict(&sent, Some("mine".into()), "secret", &me("a"), 4).clock["a"], u64::MAX);
    }

    #[test]
    fn clocks_compare_by_what_each_saw() {
        assert_eq!(order(&clock(&[("a", 1)]), &clock(&[("a", 1)])), Order::Same);
        assert_eq!(order(&clock(&[]), &clock(&[])), Order::Same);
        assert_eq!(order(&clock(&[("a", 1)]), &clock(&[("a", 2)])), Order::Before);
        assert_eq!(order(&clock(&[("a", 1), ("b", 1)]), &clock(&[("a", 1)])), Order::After);
        assert_eq!(order(&clock(&[("a", 2)]), &clock(&[("a", 1), ("b", 1)])), Order::Concurrent);
        assert_eq!(joined(&clock(&[("a", 2)]), &clock(&[("a", 1), ("b", 1)])), clock(&[("a", 2), ("b", 1)]));
    }

    #[test]
    fn a_newer_value_replaces_an_older_one_and_an_older_one_changes_nothing() {
        let a = local_change(None, &key("token"), Some("one".into()), "secret", false, &me("a"), 1);
        let b = local_change(Some(&a), &key("token"), Some("two".into()), "secret", false, &me("b"), 2);
        assert_eq!(merge(Some(&a), &b), Some(b.clone()));
        assert_eq!(merge(Some(&b), &a), None);
        assert_eq!(merge(None, &a), Some(a.clone()));
        assert_eq!(merge(Some(&b), &b), None);
        assert_eq!(b.clock, clock(&[("a", 1), ("b", 1)]));
    }

    #[test]
    fn values_changed_on_two_computers_at_once_are_both_kept_until_one_is_chosen() {
        let start = local_change(None, &key("token"), Some("one".into()), "secret", false, &me("a"), 1);
        let on_a = local_change(Some(&start), &key("token"), Some("from a".into()), "secret", false, &me("a"), 2);
        let on_b = local_change(Some(&start), &key("token"), Some("from b".into()), "secret", false, &me("b"), 3);
        let at_a = merge(Some(&on_a), &on_b).unwrap();
        let at_b = merge(Some(&on_b), &on_a).unwrap();
        // Neither is lost: each computer shows its own first, and the other kept.
        assert_eq!(at_a.current.value.as_deref(), Some("from a"));
        assert_eq!(at_a.others.iter().map(|v| v.value.clone()).collect::<Vec<_>>(), vec![Some(String::from("from b"))]);
        assert_eq!(at_b.current.value.as_deref(), Some("from b"));
        assert_eq!(at_a.clock, at_b.clock);
        // Meeting again changes nothing: they agree on which values are in conflict.
        assert_eq!(merge(Some(&at_a), &at_b), None);
        assert_eq!(merge(Some(&at_b), &at_a), None);
        // Choosing on B settles it on A too.
        let chosen = resolve(&at_b, 1, &me("b"), 4).unwrap();
        assert_eq!(chosen.current.value.as_deref(), Some("from a"));
        assert!(chosen.others.is_empty());
        assert_eq!(merge(Some(&at_a), &chosen), Some(chosen.clone()));
        assert!(resolve(&at_b, 5, &me("b"), 4).is_none(), "no such choice");
    }

    #[test]
    fn the_same_value_set_on_two_computers_is_no_conflict() {
        let on_a = local_change(None, &key("token"), Some("same".into()), "secret", false, &me("a"), 1);
        let on_b = local_change(None, &key("token"), Some("same".into()), "secret", false, &me("b"), 2);
        let merged = merge(Some(&on_a), &on_b).unwrap();
        assert!(merged.others.is_empty());
        assert_eq!(merged.clock, clock(&[("a", 1), ("b", 1)]));
    }

    #[test]
    fn a_conflict_reaches_a_third_computer_whole() {
        let on_a = local_change(None, &key("t"), Some("a".into()), "secret", false, &me("a"), 1);
        let on_b = local_change(None, &key("t"), Some("b".into()), "secret", false, &me("b"), 2);
        let at_a = merge(Some(&on_a), &on_b).unwrap();
        // C had nothing: it takes A's copy, conflict and all.
        let at_c = merge(None, &at_a).unwrap();
        assert_eq!(at_c.others.len(), 1);
        // A third value at once on C joins the conflict.
        let on_c = local_change(None, &key("t"), Some("c".into()), "secret", false, &me("c"), 3);
        let three = merge(Some(&on_c), &at_a).unwrap();
        let mut values: Vec<_> = three.others.iter().map(|v| v.value.clone().unwrap()).collect();
        values.sort();
        assert_eq!((three.current.value.as_deref(), values), (Some("c"), vec![String::from("a"), String::from("b")]));
    }

    #[test]
    fn a_cleared_value_is_kept_as_a_tombstone_that_replaces_the_value() {
        let set = local_change(None, &key("t"), Some("x".into()), "secret", false, &me("a"), 1);
        let cleared = local_change(Some(&set), &key("t"), None, "secret", true, &me("a"), 2);
        assert_eq!(merge(Some(&set), &cleared).unwrap().current.value, None);
        assert!(cleared.current.deleted);
        // A tombstone and a value set at once conflict, as any two values do.
        let set_on_b = local_change(Some(&set), &key("t"), Some("y".into()), "secret", false, &me("b"), 3);
        let merged = merge(Some(&cleared), &set_on_b).unwrap();
        assert_eq!((merged.current.value.clone(), merged.others[0].value.clone()), (None, Some(String::from("y"))));
    }

    #[test]
    fn a_change_here_becomes_an_entry_and_a_change_elsewhere_is_applied() {
        let (mut entries, mut applied) = (BTreeMap::new(), BTreeMap::new());
        let first = reconcile(&mut entries, &mut applied, &[local("t", Some("x"))], Mode::Edited, &me("a"), 1);
        assert_eq!(first.changed, vec![key("t")]);
        assert!(first.apply.is_empty());
        // Unchanged: nothing to do.
        let again = reconcile(&mut entries, &mut applied, &[local("t", Some("x"))], Mode::Edited, &me("a"), 2);
        assert_eq!(again, Reconciled::default());
        // Edited here.
        let edited = reconcile(&mut entries, &mut applied, &[local("t", Some("y"))], Mode::Edited, &me("a"), 3);
        assert_eq!(edited.changed, vec![key("t")]);
        assert_eq!(entries[&key("t")].clock, clock(&[("a", 2)]));
        // Changed on b and merged in: applied here.
        let from_b = local_change(entries.get(&key("t")), &key("t"), Some("z".into()), "secret", false, &me("b"), 4);
        merge_all(&mut entries, std::slice::from_ref(&from_b));
        let applied_now = reconcile(&mut entries, &mut applied, &[local("t", Some("y"))], Mode::Apply, &me("a"), 5);
        assert_eq!(applied_now.apply, vec![(key("t"), from_b.current.clone())]);
        assert!(applied_now.changed.is_empty());
        assert_eq!(applied[&key("t")], Some(String::from("z")));
        // Cleared here: a tombstone.
        let cleared = reconcile(&mut entries, &mut applied, &[local("t", None)], Mode::Edited, &me("a"), 6);
        assert_eq!(cleared.changed, vec![key("t")]);
        assert_eq!(entries[&key("t")].current.value, None);
        assert!(!entries[&key("t")].current.deleted, "still defined: cleared, not deleted");
    }

    #[test]
    fn a_value_lost_here_comes_back_rather_than_being_cleared_everywhere() {
        let (mut entries, mut applied) = (BTreeMap::new(), BTreeMap::new());
        reconcile(&mut entries, &mut applied, &[local("t", Some("x"))], Mode::Edited, &me("a"), 1);
        // The values were read again without it (as when the file was moved aside).
        let read = reconcile(&mut entries, &mut applied, &[local("t", None)], Mode::Apply, &me("a"), 2);
        assert_eq!(read.apply.len(), 1);
        assert_eq!(read.apply[0].1.value.as_deref(), Some("x"));
        assert!(read.changed.is_empty());
        assert_eq!(entries[&key("t")].current.value.as_deref(), Some("x"));
    }

    #[test]
    fn a_variable_switched_on_takes_the_value_kept_or_conflicts_with_a_different_one() {
        let kept = local_change(None, &key("t"), Some("theirs".into()), "secret", false, &me("b"), 1);
        // No value here: it takes theirs.
        let (mut entries, mut applied) = (BTreeMap::from([(key("t"), kept.clone())]), BTreeMap::new());
        let joined = reconcile(&mut entries, &mut applied, &[local("t", None)], Mode::Apply, &me("a"), 2);
        assert_eq!(joined.apply[0].1.value.as_deref(), Some("theirs"));
        // The same value here: nothing to do.
        let (mut entries, mut applied) = (BTreeMap::from([(key("t"), kept.clone())]), BTreeMap::new());
        let same = reconcile(&mut entries, &mut applied, &[local("t", Some("theirs"))], Mode::Apply, &me("a"), 2);
        assert_eq!(same, Reconciled::default());
        // Another value here: both kept, this one first, and passed on.
        let (mut entries, mut applied) = (BTreeMap::from([(key("t"), kept.clone())]), BTreeMap::new());
        let other = reconcile(&mut entries, &mut applied, &[local("t", Some("mine"))], Mode::Apply, &me("a"), 2);
        assert_eq!(other.changed, vec![key("t")]);
        let entry = &entries[&key("t")];
        assert_eq!((entry.current.value.as_deref(), entry.others[0].value.as_deref()), (Some("mine"), Some("theirs")));
        assert_eq!(order(&kept.clock, &entry.clock), Order::Before, "it follows theirs, so it reaches them as a conflict");
        // A variable with no value anywhere starts nothing.
        let (mut entries, mut applied) = (BTreeMap::new(), BTreeMap::new());
        assert_eq!(reconcile(&mut entries, &mut applied, &[local("t", None)], Mode::Edited, &me("a"), 1), Reconciled::default());
        assert!(entries.is_empty());
    }

    #[test]
    fn a_deleted_variable_is_marked_deleted() {
        let (mut entries, mut applied) = (BTreeMap::new(), BTreeMap::new());
        reconcile(&mut entries, &mut applied, &[local("t", Some("x"))], Mode::Edited, &me("a"), 1);
        let gone = LocalValue { defined: false, ..local("t", None) };
        reconcile(&mut entries, &mut applied, &[gone], Mode::Edited, &me("a"), 2);
        assert!(entries[&key("t")].current.deleted);
    }

    #[test]
    fn each_side_sends_only_what_the_other_lacks() {
        let x = local_change(None, &key("x"), Some("1".into()), "secret", false, &me("a"), 1);
        let y = local_change(None, &key("y"), Some("2".into()), "secret", false, &me("a"), 1);
        let y2 = local_change(Some(&y), &key("y"), Some("3".into()), "secret", false, &me("a"), 2);
        let entries = BTreeMap::from([(key("x"), x.clone()), (key("y"), y2.clone())]);
        assert_eq!(missing_from(&entries, &[x.clone(), y.clone()]), vec![y2.clone()]);
        assert_eq!(missing_from(&entries, &[]).len(), 2);
        let mut theirs = BTreeMap::from([(key("y"), y)]);
        assert_eq!(merge_all(&mut theirs, &[x.clone(), y2.clone()]), vec![key("x"), key("y")]);
        assert_eq!(merge_all(&mut theirs, &[x, y2]), Vec::<Key>::new());
    }

    #[test]
    fn a_removal_reaches_computers_that_approved_it_before_but_not_after() {
        let computer = |key: &str, added| Computer { key: key.into(), name: key.into(), added, last_synced: None };
        let mut computers = vec![computer("c", 10), computer("d", 50)];
        let mut removed = Vec::new();
        assert!(apply_removals(&mut computers, &mut removed, &[Removal { key: "c".into(), at: 20 }, Removal { key: "d".into(), at: 20 }], 30));
        assert_eq!(computers, vec![computer("d", 50)], "d was approved again after it was removed");
        assert_eq!(removed.len(), 2);
        assert!(!apply_removals(&mut computers, &mut removed, &[Removal { key: "c".into(), at: 20 }], 30), "known already");
        assert!(apply_removals(&mut computers, &mut removed, &[Removal { key: "d".into(), at: 60 }], 30), "dated a little ahead: another clock");
        assert!(computers.is_empty());
    }

    /// A removal dated further ahead of this computer's clock than any clock could be is left out, rather than kept to
    /// remove the computer again every time it's approved (one dated at the most a time can be did so for good).
    #[test]
    fn a_removal_dated_further_ahead_than_any_clock_could_be_is_left_out() {
        let now = 1_795_000_000_000;
        let computer = Computer { key: "c".into(), name: "c".into(), added: now, last_synced: None };
        let mut computers = vec![computer.clone()];
        let mut removed = Vec::new();
        let far = [Removal { key: "c".into(), at: u64::MAX }, Removal { key: "c".into(), at: now + REMOVAL_AHEAD_MS + 1 }];
        assert!(!apply_removals(&mut computers, &mut removed, &far, now));
        assert_eq!((computers.clone(), removed.len()), (vec![computer], 0));
        assert!(apply_removals(&mut computers, &mut removed, &[Removal { key: "c".into(), at: now + REMOVAL_AHEAD_MS }], now));
        assert!(computers.is_empty());
    }

    #[test]
    fn a_scope_syncs_chosen_variables_or_all_but_those_left_out() {
        let mut scope = ScopeSync::default();
        assert!(scope.is_empty() && !scope.synced("a"));
        scope.set("a", true);
        assert!(scope.synced("a") && !scope.synced("b"));
        assert_eq!(scope.names(["b"], ["c"]), BTreeSet::from([String::from("a")]), "switched on, defined here or not");
        scope.set_all(true);
        scope.set("b", false);
        assert!(scope.synced("a") && !scope.synced("b") && scope.synced("z"));
        assert_eq!(scope.names(["a", "b"], ["c"]), BTreeSet::from([String::from("a"), String::from("c")]));
        scope.set("b", true);
        assert!(scope.synced("b"));
        scope.set_all(false);
        assert!(scope.is_empty());
        let read: ScopeSync = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(read, ScopeSync::default());
    }
}
