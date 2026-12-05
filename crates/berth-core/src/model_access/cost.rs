use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::protocol::TokenUsage;

const CACHE_WRITE_5M_PER_INPUT: f64 = 1.25;
const CACHE_WRITE_1H_PER_INPUT: f64 = 2.0;
const CACHE_READ_PER_INPUT: f64 = 0.1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRate {
    pub input: f64,
    pub output: f64,
    #[serde(default)]
    pub cache_read: Option<f64>,
    #[serde(default)]
    pub cache_write_5m: Option<f64>,
    #[serde(default)]
    pub cache_write_1h: Option<f64>,
}

pub type ModelRates = BTreeMap<String, ModelRate>;

fn rate_for<'a>(rates: &'a ModelRates, model: &str) -> Option<&'a ModelRate> {
    rates
        .iter()
        .filter(|(prefix, _)| model.starts_with(prefix.as_str()))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, rate)| rate)
}

pub fn cost(usage: &TokenUsage, rates: &ModelRates) -> Option<f64> {
    let per = |count: u64, per_million: f64| count as f64 * per_million / 1_000_000.0;
    let mut total = 0.0;
    for tokens in &usage.by_model {
        let rate = rate_for(rates, &tokens.model)?;
        total += per(tokens.input, rate.input);
        total += per(tokens.output, rate.output);
        total += per(
            tokens.cache_read,
            rate.cache_read.unwrap_or(rate.input * CACHE_READ_PER_INPUT),
        );
        total += per(
            tokens.cache_write_5m,
            rate.cache_write_5m
                .unwrap_or(rate.input * CACHE_WRITE_5M_PER_INPUT),
        );
        total += per(
            tokens.cache_write_1h,
            rate.cache_write_1h
                .unwrap_or(rate.input * CACHE_WRITE_1H_PER_INPUT),
        );
    }
    Some(total)
}
