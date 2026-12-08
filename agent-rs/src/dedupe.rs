//! Duplicate removal across all transcript files, as ccusage 20.1.2 does it
//! (`rust/adapters/claude/src/dedupe.rs`).
//!
//! Claude Code writes one line per content block of a response, all with the
//! same `message.id` + `requestId` and the same usage; resumed and forked
//! sessions copy earlier lines into new files; `/btw` side questions replay a
//! main-thread response as a sidechain line. Each response must count once.
//!
//! Lines with a `message.id` but no `requestId` are matched on (id, session,
//! timestamp) and, since each content block has its own timestamp, on a
//! response key that [`ResponseChains`] derives per file from the
//! `uuid`/`parentUuid` chain (`daily/response_chain.rs`).

use crate::parse::{line_links, Entry, Speed, Usage};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    /// (message id, request id) or, without a request id, (message id, session, ts).
    Exact(Arc<str>, Option<Arc<str>>, Option<(Arc<str>, i64)>),
    /// (message id, session, response key), only without a request id.
    Response(Arc<str>, Arc<str>, Arc<str>),
    SidechainReplay(Arc<str>, Arc<str>),
    SidechainReplayEntry(Arc<str>, Arc<str>),
}

fn exact(e: &Entry, msg: &Arc<str>) -> Key {
    match &e.req {
        Some(r) => Key::Exact(msg.clone(), Some(r.clone()), None),
        None => Key::Exact(msg.clone(), None, Some((e.session.clone(), e.ts))),
    }
}

fn response(e: &Entry, msg: &Arc<str>) -> Option<Key> {
    match (&e.req, &e.resp) {
        (None, Some(r)) => Some(Key::Response(msg.clone(), e.session.clone(), r.clone())),
        _ => None,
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
        let resp = response(&e, &msg);
        let mut idx = if e.req.is_none() {
            // A block matching two slots, by timestamp and by response, joins them.
            let a = self.lookup(&ex, &msg);
            let b = resp.as_ref().and_then(|k| self.lookup(k, &msg));
            match (a, b) {
                (Some(a), Some(b)) if a != b => Some(self.merge(a, b)),
                (a, b) => a.or(b),
            }
        } else {
            self.lookup(&ex, &msg)
        };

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
                if let Some(k) = resp {
                    self.push_unique(k, i, None);
                }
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
        if let Some(k) = resp {
            self.add(k, i);
        }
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

/// A `uuid` in one session: chain nodes and tool use owners are scoped by the
/// line's effective session, since a copied transcript reuses both.
type Scoped = (Arc<str>, String);

enum Node {
    /// A line between blocks; a `tool_result` line records the response it answers.
    Link { parent: Scoped, owner: Option<u32> },
    /// A content block of response `n`.
    Block(u32),
}

struct Response {
    /// `uuid` of the response's first block.
    key: Arc<str>,
    /// (message id, input, cache writes, cache reads): blocks of one response agree.
    signature: (Arc<str>, u64, u64, u64),
}

/// Per-file grouping of request-less content blocks into responses
/// (ccusage `daily/response_chain.rs`). Claude Code writes each content block
/// of a response on its own line, with its own timestamp, linked to the
/// previous line by `parentUuid`; tool results of the response can sit in
/// between. A block joins the response of the block its chain leads back to
/// when the signatures match and every `tool_result` on the way answers that
/// same response.
pub struct ResponseChains {
    path_session: Arc<str>,
    nodes: HashMap<Scoped, Node>,
    responses: Vec<Response>,
    tool_use_owners: HashMap<Scoped, u32>,
    /// Every tracked `uuid`, any session: a cheap first test for `link`.
    uuids: HashSet<String>,
}

const PARENT_PREFIX: &[u8] = br#"{"parentUuid":""#;

/// RFC 8259 escapes an ASCII letter only as `\u00XX`: without `parentUuid`
/// or such an escape, the line has no `parentUuid` member.
fn may_spell_parent(line: &[u8]) -> bool {
    memchr::memmem::find(line, b"parentUuid").is_some()
        || (memchr::memchr(b'\\', line).is_some() && memchr::memmem::find(line, br"\u00").is_some())
}

impl ResponseChains {
    pub fn new(path_session: Arc<str>) -> Self {
        Self {
            path_session,
            nodes: HashMap::new(),
            responses: Vec::new(),
            tool_use_owners: HashMap::new(),
            uuids: HashSet::new(),
        }
    }

    /// Links are only recorded once the file has a request-less response.
    pub fn is_tracking(&self) -> bool {
        !self.responses.is_empty()
    }

    fn insert_node(&mut self, key: Scoped, node: Node) {
        self.uuids.insert(key.1.clone());
        self.nodes.insert(key, node);
    }

    /// A line that is not a readable usage record: it may connect blocks.
    /// `may_carry_usage` is set for usage lines that failed to parse; those
    /// count only when their `message.usage` is `null` or absent.
    pub fn link(&mut self, line: &[u8], may_carry_usage: bool) {
        if !self.is_tracking() {
            return;
        }
        if let Some(rest) = line.strip_prefix(PARENT_PREFIX) {
            // The parent must already be tracked (in some session).
            if let Some(end) = memchr::memchr(b'"', rest) {
                let parent = &rest[..end];
                if memchr::memchr(b'\\', parent).is_none()
                    && std::str::from_utf8(parent).is_ok_and(|p| !self.uuids.contains(p))
                {
                    return;
                }
            }
        } else if !may_spell_parent(line) {
            return;
        }
        let Some(links) = line_links(line) else {
            return;
        };
        if may_carry_usage && links.has_usage {
            return;
        }
        let (Some(_), Some(uuid), Some(parent)) = (&links.kind, &links.uuid, &links.parent) else {
            return;
        };
        let session: Arc<str> = links
            .session
            .as_deref()
            .map(Arc::from)
            .unwrap_or_else(|| self.path_session.clone());
        let parent: Scoped = (session.clone(), parent.clone());
        if !self.nodes.contains_key(&parent) {
            return;
        }
        let owner = if links.kind.as_deref() == Some("user") {
            let Some(answers) = links.answers() else {
                return;
            };
            let Some(owner) = self.response_of(&parent) else {
                return;
            };
            let all_owned = answers.iter().all(|a| {
                self.tool_use_owners.get(&(session.clone(), a.to_string())) == Some(&owner)
            });
            if !all_owned {
                return;
            }
            Some(owner)
        } else {
            None
        };
        let uuid = uuid.clone();
        self.insert_node((session, uuid), Node::Link { parent, owner });
    }

    /// Response key of a request-less usage line with message id `msg`, in
    /// effective session `session`. None when the line has no `uuid` to start
    /// a response with (or is not a JSON object).
    pub fn response_key(
        &mut self,
        line: &[u8],
        session: &Arc<str>,
        msg: &Arc<str>,
        usage: &Usage,
    ) -> Option<Arc<str>> {
        let links = line_links(line)?;
        let signature = (
            msg.clone(),
            usage.input,
            usage.cache_creation(),
            usage.cache_read,
        );
        let joined = links
            .parent
            .as_ref()
            .and_then(|p| self.chained_response(&(session.clone(), p.clone()), &signature));
        let index = match joined {
            Some(i) => i,
            None => {
                let index = u32::try_from(self.responses.len()).ok()?;
                let key: Arc<str> = Arc::from(links.uuid.as_deref()?);
                self.responses.push(Response { key, signature });
                index
            }
        };
        for t in links.tool_uses() {
            self.tool_use_owners
                .insert((session.clone(), t.to_string()), index);
        }
        if let Some(uuid) = &links.uuid {
            self.insert_node((session.clone(), uuid.clone()), Node::Block(index));
        }
        Some(self.responses[index as usize].key.clone())
    }

    /// The response whose block the chain from `current` reaches first.
    fn response_of(&self, current: &Scoped) -> Option<u32> {
        let mut current = current;
        for _ in 0..=self.nodes.len() {
            match self.nodes.get(current)? {
                Node::Link { parent, .. } => current = parent,
                Node::Block(i) => return Some(*i),
            }
        }
        None
    }

    fn chained_response(
        &self,
        parent: &Scoped,
        signature: &(Arc<str>, u64, u64, u64),
    ) -> Option<u32> {
        let mut owners = Vec::new();
        let mut current = parent;
        for _ in 0..=self.nodes.len() {
            match self.nodes.get(current)? {
                Node::Link { parent, owner } => {
                    owners.extend(*owner);
                    current = parent;
                }
                Node::Block(i) => {
                    let joins = self.responses[*i as usize].signature == *signature
                        && owners.iter().all(|o| o == i);
                    return joins.then_some(*i);
                }
            }
        }
        None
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
            resp: None,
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
