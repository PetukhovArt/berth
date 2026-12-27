use super::{
    capture::{self, digest, Reading, Source},
    sources, CodexLine, Counts, Measurement, Meter, Step,
};
use crate::model_access::delivery;
use crate::usage::AgentTranscript;
use anyhow::Result;
use berth_core::model_access::usage::{UsageBuckets, UsageEffort, USAGE_BATCH_MAX};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;

fn locate(source: &Source, input: &AgentTranscript, meter: &Meter) -> Option<PathBuf> {
    let path = (meter.locate)(input, source.session)?;
    sources::scoped(meter, input, &path)
}

fn model(name: Option<&str>) -> Option<String> {
    name.filter(|s| {
        !s.trim().is_empty() && s.len() <= 128 && !s.starts_with("sk-") && *s != "unknown"
    })
    .map(|s| digest("model", s))
}

pub(in crate::usage) fn antigravity(
    source: &Source,
    input: &AgentTranscript,
    meter: &Meter,
) -> Result<()> {
    let Some(path) = locate(source, input, meter) else {
        return Ok(());
    };
    source.page(File::open(path)?, None, false, |line, _, partial| {
        let Ok(step) = serde_json::from_slice::<Step>(line) else {
            *partial = true;
            return Ok(None);
        };
        if step.r#type != "PLANNER_RESPONSE" || step.status.is_some_and(|s| s != "DONE") {
            return Ok(None);
        }
        let (Some(input), Some(output), Some(cache_read)) = (
            step.input_tokens,
            step.output_tokens,
            step.cache_read_tokens,
        ) else {
            *partial = true;
            return Ok(None);
        };
        let Some(at_ms) = source.utc(step.created_at.as_deref().filter(|s| s.len() == 20))? else {
            *partial = true;
            return Ok(None);
        };
        let Some(owner) = source.owner(at_ms)? else {
            *partial = true;
            return Ok(None);
        };
        if source
            .owner(at_ms + 999)?
            .is_none_or(|o| o.agent != owner.agent || o.from_ms != owner.from_ms)
        {
            *partial = true;
            return Ok(None);
        }
        let model = model(step.model.as_deref());
        Ok(Some(source.attribute(
            owner,
            None,
            Reading {
                at_ms,
                origin: digest(
                    "antigravity.step",
                    &format!("{}:{}", source.session, step.step_index),
                ),
                partial: model.is_none(),
                model,
                effort: None,
                buckets: UsageBuckets {
                    input: Some(input),
                    output: Some(output),
                    cache_read: Some(cache_read),
                    ..Default::default()
                },
            },
        )))
    })?;
    Ok(())
}

impl Counts {
    fn saved(self) -> Option<delivery::Counts> {
        self.amount()?;
        Some(delivery::Counts {
            input_tokens: self.input_tokens?,
            cached_input_tokens: self.cached_input_tokens?,
            output_tokens: self.output_tokens?,
            cache_write_input_tokens: self.cache_write_input_tokens,
            reasoning_output_tokens: self.reasoning_output_tokens,
            total_tokens: self.total_tokens,
        })
    }

    fn from_saved(saved: &delivery::Counts) -> Self {
        Self {
            input_tokens: Some(saved.input_tokens),
            cached_input_tokens: Some(saved.cached_input_tokens),
            output_tokens: Some(saved.output_tokens),
            cache_write_input_tokens: saved.cache_write_input_tokens,
            reasoning_output_tokens: saved.reasoning_output_tokens,
            total_tokens: saved.total_tokens,
        }
    }

    fn buckets(self, reasoning: Option<u64>) -> Option<UsageBuckets> {
        let amount = self.amount()?;
        Some(UsageBuckets {
            input: Some(amount.input),
            output: Some(amount.output),
            cache_read: Some(amount.cache_read),
            cache_write_5m: None,
            cache_write_1h: None,
            reasoning,
        })
    }
}

pub(in crate::usage) fn codex(
    source: &Source,
    input: &AgentTranscript,
    meter: &Meter,
) -> Result<()> {
    let Some(path) = locate(source, input, meter) else {
        return Ok(());
    };
    let mut head = Vec::new();
    let mut file = File::open(&path)?;
    BufReader::new(file.by_ref().take(1024 * 1024)).read_until(b'\n', &mut head)?;
    #[derive(serde::Deserialize)]
    struct Header {
        r#type: String,
        timestamp: String,
        payload: Session,
    }
    #[derive(serde::Deserialize)]
    struct Session {
        id: String,
    }
    let Ok(meta) = serde_json::from_slice::<Header>(&head) else {
        return Ok(());
    };
    if !head.ends_with(b"\n") || meta.r#type != "session_meta" || meta.payload.id != source.session
    {
        return Ok(());
    }
    let Some(start) = source.utc(Some(&meta.timestamp))? else {
        return Ok(());
    };
    source.page(file, None, false, |line, state, partial| {
        let Ok(row) = serde_json::from_slice::<CodexLine>(line) else {
            *partial = true;
            return Ok(None);
        };
        let payload = row.payload;
        if row.r#type == "turn_context" {
            state.model_digest = model(payload.model.as_deref());
            state.effort = payload
                .effort
                .and_then(|s| serde_json::from_value::<UsageEffort>(s.into()).ok());
            return Ok(None);
        }
        if row.r#type != "event_msg" || payload.r#type.as_deref() != Some("token_count") {
            return Ok(None);
        }
        let info = match payload.info {
            Measurement::Data(info) => info,
            Measurement::Null(()) if payload.rate_limits.is_object() => return Ok(None),
            _ => {
                *partial = true;
                return Ok(None);
            }
        };
        let Some(endpoint) = info.total_token_usage else {
            *partial = true;
            return Ok(None);
        };
        let Some(saved) = endpoint.saved() else {
            *partial = true;
            return Ok(None);
        };
        let previous = state.previous.as_ref().map(Counts::from_saved);
        let diff = match previous {
            Some(prev) => endpoint.delta(prev),
            None => Some(endpoint),
        };
        let Some(diff) = diff else {
            *partial = true;
            return Ok(None);
        };
        let reasoning = match previous {
            Some(prev) => endpoint
                .reasoning_output_tokens
                .zip(prev.reasoning_output_tokens)
                .and_then(|(a, b)| a.checked_sub(b)),
            None => endpoint.reasoning_output_tokens,
        }
        .filter(|&n| diff.output_tokens.is_some_and(|o| n <= o));
        let Some(buckets) = diff.buckets(reasoning) else {
            *partial = true;
            return Ok(None);
        };
        if !buckets.positive() && diff.cache_write_input_tokens == 0 {
            let bounds = previous
                .and_then(|p| p.reasoning_output_tokens)
                .map_or((0, saved.output_tokens), |r| (r, r));
            if !endpoint.confirms(bounds, info.last_token_usage) {
                *partial = true;
            } else if previous.is_none() {
                state.previous = Some(saved);
            }
            return Ok(None);
        }
        let origin = digest(
            "codex.endpoint",
            &format!(
                "{}:{}:{}",
                source.session, saved.input_tokens, saved.output_tokens
            ),
        );
        state.previous = Some(saved);
        if !buckets.positive() {
            *partial = true;
            return Ok(None);
        }
        let exact = info.last_token_usage.is_some_and(|last| {
            last.amount() == diff.amount()
                && last
                    .reasoning_output_tokens
                    .zip(reasoning)
                    .is_none_or(|(a, b)| a == b)
        });
        if previous.is_none() && !exact {
            *partial = true;
            return Ok(None);
        }
        let Some(at_ms) = source
            .utc(row.timestamp.as_deref())?
            .filter(|&t| t >= start)
        else {
            *partial = true;
            return Ok(None);
        };
        let Some(owner) = source.owner(at_ms)? else {
            *partial = true;
            return Ok(None);
        };
        let model = state.model_digest.clone().filter(|_| exact);
        Ok(Some(source.attribute(
            owner,
            None,
            Reading {
                at_ms,
                origin,
                partial: model.is_none()
                    || reasoning.is_none()
                    || diff.cache_write_input_tokens > 0,
                model,
                effort: state.effort.filter(|_| exact),
                buckets,
            },
        )))
    })?;
    Ok(())
}

// SQLite rounds fractional seconds. Preserve the millisecond containing the event.
fn ended_at(source: &Source, stamp: &str) -> Result<Option<i64>> {
    if !stamp.is_ascii() || stamp.len() < 20 || stamp.len() > 35 {
        return Ok(None);
    }
    let (time, offset) = if let Some(time) = stamp.strip_suffix('Z') {
        (time, 0)
    } else {
        let (time, zone) = stamp.split_at(stamp.len() - 6);
        let [sign @ (b'+' | b'-'), a @ b'0'..=b'9', b @ b'0'..=b'9', b':', c @ b'0'..=b'9', d @ b'0'..=b'9'] =
            zone.as_bytes()
        else {
            return Ok(None);
        };
        let hours = (a - b'0') * 10 + (b - b'0');
        let minutes = (c - b'0') * 10 + (d - b'0');
        if hours > 23 || minutes > 59 {
            return Ok(None);
        }
        (
            time,
            (i64::from(hours) * 60 + i64::from(minutes))
                * if *sign == b'+' { 60000 } else { -60000 },
        )
    };
    let (time, ms) = if let Some((whole, fraction)) = time.split_once('.') {
        if fraction.is_empty()
            || fraction.len() > 9
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return Ok(None);
        }
        (whole, format!("{fraction:0<3}"))
    } else {
        (time, "000".to_owned())
    };
    if time.len() != 19 {
        return Ok(None);
    }
    Ok(source
        .utc(Some(&format!("{time}.{}Z", &ms[..3])))?
        .map(|t| t - offset))
}

pub(in crate::usage) fn grok(
    source: &Source,
    input: &AgentTranscript,
    meter: &Meter,
) -> Result<()> {
    let Some(path) = locate(source, input, meter) else {
        return Ok(());
    };
    let mut bytes = Vec::new();
    const MAX: u64 = 1024 * 1024;
    File::open(path)?.take(MAX + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX {
        return Ok(());
    }
    let progress = source.resume(None)?;
    let hash = berth_core::webhooks::hmac_sha256(b"berth.usage.v2.snapshot", &bytes);
    let anchor_hash = u64::from_le_bytes(hash[..8].try_into()?);
    let mut cursor = progress
        .cursor
        .clone()
        .filter(|s| s.anchor_hash == anchor_hash)
        .unwrap_or(delivery::Cursor {
            first_positive: true,
            anchor_hash,
            ..Default::default()
        });
    let Some((data, mut partial)) = super::grok_summary(&bytes, source.session) else {
        return Ok(());
    };
    if data.session_id.is_none() || data.turns.is_empty() {
        return Ok(());
    }
    let mut batch = None;
    for turn in data.turns.iter().skip(cursor.offset as usize).take(2048) {
        cursor.offset += 1;
        let Some(id) = turn.turn_number else {
            partial = true;
            continue;
        };
        let Some(at_ms) = ended_at(source, turn.ended_at.as_deref().unwrap_or_default())? else {
            partial = true;
            continue;
        };
        let Some(owner) = source.owner(at_ms)? else {
            partial = true;
            continue;
        };
        let Some(buckets) = turn.counts.buckets(turn.counts.reasoning_output_tokens) else {
            partial = true;
            continue;
        };
        let model = model(turn.primary_model_id.as_deref());
        let (actor, event) = source.attribute(
            owner,
            None,
            Reading {
                at_ms,
                origin: digest("grok.turn", &format!("{}:{}", source.session, id)),
                partial: partial
                    || model.is_none()
                    || buckets.reasoning.is_none()
                    || turn.counts.cache_write_input_tokens > 0,
                model,
                effort: None,
                buckets,
            },
        );
        if !capture::append(&mut batch, actor, event, &mut partial) {
            cursor.offset -= 1;
            break;
        }
        if batch
            .as_ref()
            .is_some_and(|b| b.events.len() == USAGE_BATCH_MAX)
        {
            break;
        }
    }
    if progress.cursor.as_ref() != Some(&cursor) {
        progress.enqueue(source.store, &cursor, batch.as_ref(), partial)?;
    }
    Ok(())
}
