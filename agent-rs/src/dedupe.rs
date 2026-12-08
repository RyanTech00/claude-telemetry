//! Duplicate removal across all transcript files, as ccusage 20.1.2 does it
//! (`rust/adapters/claude/src/dedupe.rs`).
//!
//! Claude Code writes one line per content block of a response, all with the
//! same `message.id` + `requestId` and the same usage; resumed and forked
//! sessions copy earlier lines into new files; `/btw` side questions replay a
//! main-thread response as a sidechain line. Each response must count once.
//!
//! Not ported yet: ccusage's "response chain" merge for lines that have a
//! `message.id` but no `requestId` (content blocks of one response linked
//! through `parentUuid`). Today only `<synthetic>` lines lack a `requestId`, and
//! they carry no tokens. Such lines are deduped on (id, session, timestamp).

use crate::parse::{Entry, Speed};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    /// (message id, request id) or, without a request id, (message id, session, ts).
    Exact(Arc<str>, Option<Arc<str>>, Option<(Arc<str>, i64)>),
    SidechainReplay(Arc<str>, Arc<str>),
    SidechainReplayEntry(Arc<str>, Arc<str>),
}

fn exact(e: &Entry, msg: &Arc<str>) -> Key {
    match &e.req {
        Some(r) => Key::Exact(msg.clone(), Some(r.clone()), None),
        None => Key::Exact(msg.clone(), None, Some((e.session.clone(), e.ts))),
    }
}

fn rank(e: &Entry) -> (Speed, bool, bool) {
    (e.usage.speed, e.usage.split.is_some(), e.cost_usd.is_some())
}

/// Should `cand` replace `cur`? Main thread first, then more tokens, then the
/// richer record. A full tie keeps the copy seen first.
fn should_replace(cand: &Entry, cur: &Entry) -> bool {
    if cand.sidechain != cur.sidechain {
        return cur.sidechain;
    }
    let (a, b) = (cand.usage.total(), cur.usage.total());
    if a != b {
        return a > b;
    }
    rank(cand) > rank(cur)
}

/// A slot index, and the session it stands for when it was registered under another one.
type Slot = (usize, Option<Arc<str>>);

#[derive(Default)]
pub struct Deduper {
    slots: Vec<Entry>,
    buckets: HashMap<Key, Vec<Slot>>,
    merged: HashMap<usize, usize>,
}

impl Deduper {
    fn resolve(&self, mut i: usize) -> usize {
        while let Some(&j) = self.merged.get(&i) {
            i = j;
        }
        i
    }

    fn lookup(&self, key: &Key, msg: &str) -> Option<usize> {
        self.buckets.get(key)?.iter().find_map(|(i, _)| {
            let r = self.resolve(*i);
            (self.slots[r].msg.as_deref() == Some(msg)).then_some(r)
        })
    }

    fn push_unique(&mut self, key: Key, i: usize, alias: Option<Arc<str>>) {
        let b = self.buckets.entry(key).or_default();
        if !b.iter().any(|(j, a)| *j == i && *a == alias) {
            b.push((i, alias));
        }
    }

    fn add(&mut self, key: Key, i: usize) {
        self.buckets.entry(key).or_default().push((i, None));
    }

    fn merge(&mut self, kept: usize, other: usize) -> usize {
        if should_replace(&self.slots[other], &self.slots[kept]) {
            self.slots.swap(kept, other);
        }
        self.merged.insert(other, kept);
        kept
    }

    pub fn push(&mut self, e: Entry) {
        let Some(msg) = e.msg.clone() else {
            self.slots.push(e);
            return;
        };
        let ex = exact(&e, &msg);
        let mut idx = self.lookup(&ex, &msg);

        let replay_key = if e.sidechain {
            Key::SidechainReplay(msg.clone(), e.session.clone())
        } else {
            Key::SidechainReplayEntry(msg.clone(), e.session.clone())
        };
        let replayed = self.buckets.get(&replay_key).and_then(|b| {
            b.iter().find_map(|(i, alias)| {
                let r = self.resolve(*i);
                let s = &self.slots[r];
                let same_session = alias.as_ref().unwrap_or(&s.session) == &e.session;
                let ok = s.msg.as_deref() == Some(&*msg)
                    && same_session
                    && (e.sidechain || s.sidechain || (e.req.is_some() && s.req.is_none()));
                ok.then_some(r)
            })
        });

        match idx {
            Some(i) if !e.sidechain => {
                if let Some(r) = replayed {
                    if r != i {
                        idx = Some(self.merge(i, r));
                    }
                }
            }
            Some(_) => {}
            None => idx = replayed,
        }

        if let Some(i) = idx {
            if self.slots[i].session != e.session {
                let other = self.slots[i].session.clone();
                for ss in [e.session.clone(), other] {
                    self.push_unique(
                        Key::SidechainReplay(msg.clone(), ss.clone()),
                        i,
                        Some(ss.clone()),
                    );
                    self.push_unique(
                        Key::SidechainReplayEntry(msg.clone(), ss.clone()),
                        i,
                        Some(ss),
                    );
                }
            }
            if e.req.is_none() {
                self.push_unique(ex.clone(), i, None);
            }
            if should_replace(&e, &self.slots[i]) {
                let (session, side) = (e.session.clone(), e.sidechain);
                let prev = std::mem::replace(&mut self.slots[i], e);
                if exact(&prev, &msg) != ex {
                    self.push_unique(ex, i, None);
                }
                if prev.session != session || prev.sidechain != side {
                    self.push_unique(Key::SidechainReplay(msg.clone(), session.clone()), i, None);
                    if side {
                        self.push_unique(Key::SidechainReplayEntry(msg, session), i, None);
                    }
                }
            }
            return;
        }

        let i = self.slots.len();
        let (session, side) = (e.session.clone(), e.sidechain);
        self.slots.push(e);
        self.add(ex, i);
        self.add(Key::SidechainReplay(msg.clone(), session.clone()), i);
        if side {
            self.add(Key::SidechainReplayEntry(msg, session), i);
        }
    }

    /// Surviving entries, in the position of the first copy of each.
    pub fn finish(self) -> Vec<Entry> {
        let merged = self.merged;
        self.slots
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !merged.contains_key(i))
            .map(|(_, e)| e)
            .collect()
    }
}

pub fn dedupe(entries: impl IntoIterator<Item = Entry>) -> Vec<Entry> {
    let mut d = Deduper::default();
    for e in entries {
        d.push(e);
    }
    d.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Usage;

    fn entry(
        msg: &str,
        req: Option<&str>,
        session: &str,
        side: bool,
        output: u64,
        file: u32,
    ) -> Entry {
        Entry {
            ts: 1_000,
            msg: Some(Arc::from(msg)),
            req: req.map(Arc::from),
            session: Arc::from(session),
            sidechain: side,
            usage: Usage {
                input: 1,
                output,
                ..Default::default()
            },
            model: Some(Arc::from("claude-opus-5")),
            cost_usd: None,
            file,
        }
    }

    #[test]
    fn same_message_and_request_counts_once_across_files() {
        let out = dedupe([
            entry("m1", Some("r1"), "s1", false, 5, 0),
            entry("m1", Some("r1"), "s1", false, 5, 0),
            entry("m1", Some("r1"), "s2", false, 5, 1),
            entry("m2", Some("r2"), "s1", false, 5, 0),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].file, 0);
    }

    #[test]
    fn larger_copy_wins_and_keeps_the_first_position() {
        let out = dedupe([
            entry("m1", Some("r1"), "s1", false, 5, 0),
            entry("m2", Some("r2"), "s1", false, 1, 0),
            entry("m1", Some("r1"), "s1", false, 9, 1),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].msg.as_deref(), Some("m1"));
        assert_eq!(out[0].usage.output, 9);
    }

    #[test]
    fn main_thread_beats_sidechain() {
        let out = dedupe([
            entry("m1", Some("r1"), "s1", true, 50, 0),
            entry("m1", Some("r1"), "s1", false, 5, 0),
        ]);
        assert_eq!(out.len(), 1);
        assert!(!out[0].sidechain);
    }

    #[test]
    fn sidechain_replay_with_a_new_request_id_is_dropped() {
        let out = dedupe([
            entry("m1", Some("r1"), "s1", false, 5, 0),
            entry("m1", Some("r9"), "s1", true, 5, 0),
            entry("m1", Some("r8"), "s2", true, 5, 0),
        ]);
        // The replay in s1 is dropped; the one in another session is not.
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn without_message_id_nothing_is_deduped() {
        let mut a = entry("x", Some("r1"), "s1", false, 5, 0);
        a.msg = None;
        assert_eq!(dedupe([a.clone(), a]).len(), 2);
    }

    #[test]
    fn without_request_id_the_timestamp_is_part_of_the_key() {
        let a = entry("m1", None, "s1", false, 5, 0);
        let mut b = a.clone();
        b.ts += 1;
        assert_eq!(dedupe([a.clone(), a.clone()]).len(), 1);
        assert_eq!(dedupe([a, b]).len(), 2);
    }
}
