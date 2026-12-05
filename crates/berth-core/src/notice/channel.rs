use super::{Fact, Observed};
use crate::protocol::ChannelSummary;

pub const CHANNEL_UNREAD: &str = "channelUnread";
pub const KINDS: [&str; 1] = [CHANNEL_UNREAD];

pub fn object(key: &str) -> String {
    format!("channel:{key}")
}

pub fn observed(channels: &[ChannelSummary]) -> Vec<Observed> {
    channels
        .iter()
        .map(|channel| Observed {
            object: object(&channel.key),
            draft: false,
            facts: vec![Fact::Messages {
                signal: CHANNEL_UNREAD.into(),
                count: u64::try_from(channel.unread).unwrap_or(0),
            }],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Gate, BURST_MS};
    use super::*;

    fn channel(key: &str, unread: i64) -> ChannelSummary {
        ChannelSummary {
            key: key.into(),
            head: 0,
            unread,
            shared: false,
            mine: false,
            people_wrote: false,
        }
    }

    #[test]
    fn the_unread_count_is_a_message_count_keyed_by_the_channel() {
        let observed = observed(&[channel("APP-1", 4), channel("general", -1)]);
        assert_eq!(observed[0].object, "channel:APP-1");
        assert_eq!(
            observed[0].facts,
            [Fact::Messages {
                signal: CHANNEL_UNREAD.into(),
                count: 4
            }]
        );
        assert_eq!(
            observed[1].facts,
            [Fact::Messages {
                signal: CHANNEL_UNREAD.into(),
                count: 0
            }]
        );
    }

    #[test]
    fn unread_waiting_at_start_stays_quiet() {
        let mut gate = Gate::default();
        assert!(gate
            .poll(0, Some(&observed(&[channel("APP-1", 5)])))
            .is_empty());
        assert!(gate.poll(BURST_MS, None).is_empty());
    }

    #[test]
    fn a_burst_of_messages_raises_one_notice_with_its_count() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&observed(&[channel("APP-1", 1)])));
        assert!(gate
            .poll(30_000, Some(&observed(&[channel("APP-1", 3)])))
            .is_empty());
        assert!(gate
            .poll(60_000, Some(&observed(&[channel("APP-1", 4)])))
            .is_empty());
        let raised = gate.poll(30_000 + BURST_MS, None);
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].object, "channel:APP-1");
        assert_eq!(raised[0].count, 3);
    }

    #[test]
    fn messages_after_you_read_the_channel_raise_again() {
        let mut gate = Gate::default();
        gate.poll(0, Some(&observed(&[channel("APP-1", 2)])));
        gate.poll(30_000, Some(&observed(&[channel("APP-1", 0)])));
        gate.poll(60_000, Some(&observed(&[channel("APP-1", 1)])));
        let raised = gate.poll(60_000 + BURST_MS, None);
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].count, 1);
    }
}
