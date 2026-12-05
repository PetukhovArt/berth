use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub mod channel;
pub mod forge;
pub mod task;

pub const HOLD_MS: i64 = 180_000;
pub const BURST_MS: i64 = 60_000;

pub fn kind(signal: &str) -> &str {
    signal.split_once(':').map_or(signal, |(kind, _)| kind)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fact {
    Held { signal: String },
    Messages { signal: String, count: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    pub object: String,
    pub draft: bool,
    pub facts: Vec<Fact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub object: String,
    pub label: String,
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub object: String,
    pub signals: BTreeSet<String>,
    pub count: u64,
}

#[derive(Debug, Clone, Copy)]
struct Hold {
    since: i64,
    raised: bool,
}

#[derive(Debug, Default)]
struct Pending {
    first_at: i64,
    held: bool,
    signals: BTreeSet<String>,
    count: u64,
}

type Key = (String, String);

#[derive(Debug, Default)]
pub struct Gate {
    baseline: bool,
    holds: BTreeMap<Key, Hold>,
    counts: BTreeMap<Key, u64>,
    pending: BTreeMap<String, Pending>,
}

impl Gate {
    pub fn poll(&mut self, now: i64, observed: Option<&[Observed]>) -> Vec<Notice> {
        if let Some(observed) = observed {
            let first = !self.baseline;
            self.baseline = true;
            self.observe(now, observed, first);
        }
        self.flush(now)
    }

    pub fn waiting(&self, on: impl Fn(&str) -> bool) -> usize {
        self.holds
            .iter()
            .filter(|((_, signal), hold)| hold.raised && on(signal))
            .map(|((object, _), _)| object)
            .collect::<BTreeSet<_>>()
            .len()
    }

    fn observe(&mut self, now: i64, observed: &[Observed], first: bool) {
        let mut seen_holds = BTreeSet::new();
        let mut seen_counts = BTreeSet::new();
        for item in observed {
            for fact in &item.facts {
                match fact {
                    Fact::Held { signal } => {
                        if item.draft {
                            continue;
                        }
                        let key = (item.object.clone(), signal.clone());
                        seen_holds.insert(key.clone());
                        let hold = self.holds.entry(key).or_insert(Hold {
                            since: now,
                            raised: first,
                        });
                        if !hold.raised && now - hold.since >= HOLD_MS {
                            hold.raised = true;
                            self.raise(now, &item.object, signal, 1, true);
                        }
                    }
                    Fact::Messages { signal, count } => {
                        let key = (item.object.clone(), signal.clone());
                        seen_counts.insert(key.clone());
                        let before = self.counts.insert(key, *count);
                        if let Some(before) = before {
                            if *count > before && !item.draft {
                                self.raise(now, &item.object, signal, count - before, false);
                            }
                        }
                    }
                }
            }
        }
        self.holds.retain(|key, _| seen_holds.contains(key));
        self.counts.retain(|key, _| seen_counts.contains(key));
    }

    fn raise(&mut self, now: i64, object: &str, signal: &str, count: u64, held: bool) {
        let pending = self
            .pending
            .entry(object.to_string())
            .or_insert_with(|| Pending {
                first_at: now,
                ..Pending::default()
            });
        pending.held |= held;
        pending.signals.insert(signal.to_string());
        pending.count += count;
    }

    fn flush(&mut self, now: i64) -> Vec<Notice> {
        let due: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| p.held || now - p.first_at >= BURST_MS)
            .map(|(object, _)| object.clone())
            .collect();
        due.into_iter()
            .filter_map(|object| {
                self.pending.remove(&object).map(|p| Notice {
                    object,
                    signals: p.signals,
                    count: p.count,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn held(object: &str, signal: &str) -> Observed {
        Observed {
            object: object.into(),
            draft: false,
            facts: vec![Fact::Held {
                signal: signal.into(),
            }],
        }
    }

    fn messages(object: &str, count: u64) -> Observed {
        Observed {
            object: object.into(),
            draft: false,
            facts: vec![Fact::Messages {
                signal: "thread".into(),
                count,
            }],
        }
    }

    fn objects(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|n| n.object.as_str()).collect()
    }

    #[test]
    fn the_first_poll_is_a_silent_baseline() {
        let mut gate = Gate::default();
        assert!(gate
            .poll(0, Some(&[held("mr-1", "reviewer"), messages("mr-2", 4)]))
            .is_empty());
        assert!(gate
            .poll(
                10 * MIN,
                Some(&[held("mr-1", "reviewer"), messages("mr-2", 4)])
            )
            .is_empty());
    }

    #[test]
    fn a_held_signal_raises_once_after_three_minutes() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[]));
        assert!(gate.poll(MIN, Some(&[held("mr-1", "reviewer")])).is_empty());
        assert!(gate
            .poll(3 * MIN, Some(&[held("mr-1", "reviewer")]))
            .is_empty());
        let raised = gate.poll(4 * MIN, Some(&[held("mr-1", "reviewer")]));
        assert_eq!(objects(&raised), ["mr-1"]);
        assert!(gate
            .poll(9 * MIN, Some(&[held("mr-1", "reviewer")]))
            .is_empty());
    }

    #[test]
    fn a_signal_that_goes_and_comes_back_starts_a_new_cycle() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[]));
        gate.poll(MIN, Some(&[held("mr-1", "reviewer")]));
        assert_eq!(
            gate.poll(4 * MIN, Some(&[held("mr-1", "reviewer")])).len(),
            1
        );
        gate.poll(5 * MIN, Some(&[]));
        assert!(gate
            .poll(6 * MIN, Some(&[held("mr-1", "reviewer")]))
            .is_empty());
        assert_eq!(
            gate.poll(9 * MIN, Some(&[held("mr-1", "reviewer")])).len(),
            1
        );
    }

    #[test]
    fn a_draft_stays_silent_and_its_hold_restarts_when_it_is_ready() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[]));
        let mut draft = held("mr-1", "reviewer");
        draft.draft = true;
        gate.poll(MIN, Some(&[draft.clone()]));
        assert!(gate.poll(5 * MIN, Some(&[draft])).is_empty());
        assert!(gate
            .poll(6 * MIN, Some(&[held("mr-1", "reviewer")]))
            .is_empty());
        assert!(gate
            .poll(8 * MIN, Some(&[held("mr-1", "reviewer")]))
            .is_empty());
        assert_eq!(
            gate.poll(9 * MIN, Some(&[held("mr-1", "reviewer")])).len(),
            1
        );
    }

    #[test]
    fn a_burst_of_messages_is_one_notice_with_its_count() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[messages("mr-1", 2)]));
        assert!(gate.poll(10_000, Some(&[messages("mr-1", 3)])).is_empty());
        assert!(gate.poll(40_000, Some(&[messages("mr-1", 5)])).is_empty());
        let raised = gate.poll(75_000, Some(&[messages("mr-1", 5)]));
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].count, 3);
        assert!(gate.poll(200_000, Some(&[messages("mr-1", 5)])).is_empty());
    }

    #[test]
    fn two_signals_on_one_object_are_one_notice() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[messages("mr-1", 1)]));
        let both = |count| Observed {
            object: "mr-1".into(),
            draft: false,
            facts: vec![
                Fact::Held {
                    signal: "reviewer".into(),
                },
                Fact::Messages {
                    signal: "thread".into(),
                    count,
                },
            ],
        };
        gate.poll(MIN, Some(&[both(1)]));
        let raised = gate.poll(4 * MIN, Some(&[both(2)]));
        assert_eq!(raised.len(), 1);
        assert_eq!(
            raised[0].signals,
            BTreeSet::from(["reviewer".to_string(), "thread".to_string()])
        );
    }

    #[test]
    fn waiting_counts_objects_with_a_raised_hold_of_a_kind_that_is_on() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[held("mr-1", "reviewer"), held("mr-1", "queued")]));
        gate.poll(
            MIN,
            Some(&[
                held("mr-1", "reviewer"),
                held("mr-1", "queued"),
                held("mr-2", "reviewer"),
            ]),
        );
        assert_eq!(gate.waiting(|_| true), 1);
        gate.poll(
            4 * MIN,
            Some(&[held("mr-1", "queued"), held("mr-2", "reviewer")]),
        );
        assert_eq!(gate.waiting(|_| true), 2);
        assert_eq!(gate.waiting(|signal| signal == "queued"), 1);
    }

    #[test]
    fn a_failed_poll_keeps_the_state() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&[]));
        gate.poll(MIN, Some(&[held("mr-1", "reviewer")]));
        assert!(gate.poll(2 * MIN, None).is_empty());
        assert_eq!(
            gate.poll(4 * MIN, Some(&[held("mr-1", "reviewer")])).len(),
            1
        );
    }
}
