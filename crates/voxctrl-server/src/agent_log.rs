//! The agent turns clients have run, kept so one client's History can show
//! what was said from another ("VoxCtrl Keys", "Phone assistant").
//!
//! Memory only, a bounded number of turns, gone on restart: this server never
//! writes anyone's words to disk. A turn is handed to each *other* client
//! once, the next time that client asks, and is never handed back to the
//! client that ran it.

use std::collections::{HashMap, VecDeque};

use serde::Serialize;

/// Turns kept. A client away for longer than this many turns misses the
/// oldest ones.
const KEPT: usize = 100;
/// Clients whose place in the log is remembered.
const MAX_CLIENTS: usize = 64;

/// Where a turn was said, as clients name themselves.
pub fn source_of(given: Option<&str>) -> &'static str {
    match given.map(str::trim) {
        Some("desktop") => "desktop",
        Some("keys") => "keys",
        Some("assistant") => "assistant",
        _ => "unknown",
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LoggedTurn {
    pub seq: u64,
    /// Seconds since 1970.
    pub at: u64,
    /// `desktop`, `keys`, `assistant` or `unknown`.
    pub source: &'static str,
    pub said: String,
    pub reply: String,
    #[serde(skip)]
    client: Option<String>,
}

#[derive(Default)]
pub struct AgentLog {
    turns: VecDeque<LoggedTurn>,
    next_seq: u64,
    /// The last turn each client has been given.
    given: HashMap<String, u64>,
}

impl AgentLog {
    pub fn record(&mut self, source: &'static str, client: Option<String>, said: String, reply: String) {
        self.next_seq += 1;
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.turns.push_back(LoggedTurn { seq: self.next_seq, at, source, said, reply, client });
        while self.turns.len() > KEPT {
            self.turns.pop_front();
        }
    }

    /// The turns `client` has not been given yet and did not run itself.
    /// A client seen for the first time starts from now: it is not handed the
    /// backlog from before it existed.
    pub fn take_for(&mut self, client: &str) -> Vec<LoggedTurn> {
        let latest = self.next_seq;
        let Some(after) = self.given.insert(client.to_string(), latest) else {
            if self.given.len() > MAX_CLIENTS {
                // Forget whoever is furthest behind; they start from now again.
                if let Some(oldest) = self.given.iter().min_by_key(|(_, seq)| **seq).map(|(c, _)| c.clone()) {
                    self.given.remove(&oldest);
                }
            }
            return Vec::new();
        };
        self.turns.iter().filter(|t| t.seq > after && t.client.as_deref() != Some(client)).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: &str = "aaaaaaaaaaaaaaaa";
    const PHONE: &str = "bbbbbbbbbbbbbbbb";

    #[test]
    fn a_turn_reaches_every_other_client_once_and_never_its_own() {
        let mut log = AgentLog::default();
        assert!(log.take_for(DESK).is_empty(), "a new client starts from now");
        log.record("keys", Some(PHONE.into()), "did the backup run".into(), "Yes, at 2 a.m.".into());
        log.record("desktop", Some(DESK.into()), "how big was it".into(), "4 gigabytes.".into());

        let seen = log.take_for(DESK);
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].source, seen[0].said.as_str()), ("keys", "did the backup run"));
        assert!(log.take_for(DESK).is_empty(), "nothing is handed over twice");

        log.record("assistant", None, "what's next".into(), "Lunch.".into());
        assert_eq!(log.take_for(DESK).len(), 1);
    }

    #[test]
    fn only_a_bounded_number_of_turns_is_kept() {
        let mut log = AgentLog::default();
        log.take_for(DESK);
        for n in 0..KEPT + 20 {
            log.record("keys", None, format!("turn {n}"), String::new());
        }
        let seen = log.take_for(DESK);
        assert_eq!(seen.len(), KEPT);
        assert_eq!(seen[0].said, "turn 20");
    }

    #[test]
    fn unknown_sources_are_named_as_such() {
        assert_eq!(source_of(Some(" keys ")), "keys");
        assert_eq!(source_of(Some("my-own-client")), "unknown");
        assert_eq!(source_of(None), "unknown");
    }
}
