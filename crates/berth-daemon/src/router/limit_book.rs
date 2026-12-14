use berth_core::{AgentKind, UsageWindow};
use std::collections::HashMap;
use std::sync::Mutex;

pub const UNKNOWN_RESET_MS: i64 = 60 * 60_000;

#[derive(Default)]
pub struct LimitBook(Mutex<HashMap<AgentKind, i64>>);

impl LimitBook {
    pub fn note(&self, kind: AgentKind, resets_at_ms: Option<i64>, now_ms: i64) {
        let until = resets_at_ms
            .filter(|at| *at > now_ms)
            .unwrap_or(now_ms + UNKNOWN_RESET_MS);
        let mut book = self.0.lock().unwrap();
        let entry = book.entry(kind).or_insert(until);
        *entry = (*entry).max(until);
    }

    pub fn lift(&self, kind: AgentKind) -> bool {
        self.0.lock().unwrap().remove(&kind).is_some()
    }

    pub fn as_full_windows(&self, now_ms: i64) -> Vec<UsageWindow> {
        let mut book = self.0.lock().unwrap();
        book.retain(|_, until| *until > now_ms);
        book.iter()
            .map(|(kind, until)| UsageWindow {
                kind: *kind,
                window_minutes: 0,
                used_percent: 100.0,
                resets_at_ms: *until,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noted_kind_stays_full_until_its_reset_or_a_lift() {
        let book = LimitBook::default();
        book.note(AgentKind::Grok, None, 1_000);
        book.note(AgentKind::Codex, Some(5_000), 1_000);
        assert_eq!(book.as_full_windows(1_000).len(), 2);
        let later = book.as_full_windows(5_000);
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].kind, AgentKind::Grok);
        assert!(book.lift(AgentKind::Grok));
        assert!(book.as_full_windows(5_000).is_empty());
    }
}
