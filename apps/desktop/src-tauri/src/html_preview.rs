use std::sync::OnceLock;

use berth_core::html_preview::Registry;
pub use berth_core::html_preview::{Opened, Served, HEADERS};
use tokio::task::spawn_blocking;

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::default)
}

fn fresh_token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub async fn html_preview_open(path: String) -> Result<Opened, String> {
    spawn_blocking(move || registry().open_with(&path, fresh_token))
        .await
        .map_err(|error| error.to_string())?
}

pub fn serve(request: &str) -> Option<Served> {
    registry().serve(request)
}
