use serde::Serialize;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub(crate) group: Option<String>,
    pub(crate) models: Vec<String>,
    pub(crate) duration_minutes: u32,
    pub(crate) remaining_percent: Option<f64>,
    pub(crate) reset_at: Option<String>,
    pub(crate) resets_at_ms: Option<i64>,
    pub(crate) used_usd: Option<f64>,
    pub(crate) limit_usd: Option<f64>,
}

pub async fn subscription_quota_read(id: String) -> Result<Vec<QuotaWindow>, String> {
    crate::driver::quota::read(&id).await
}
