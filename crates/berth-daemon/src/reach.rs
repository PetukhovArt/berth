use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MOST_ENDPOINTS: usize = 64;

static REACHED: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
static PROBING: AtomicBool = AtomicBool::new(false);

pub(crate) fn reported() -> Value {
    serde_json::to_value(&*REACHED.lock().unwrap()).unwrap_or_default()
}

pub(crate) fn probe_later(endpoints: Vec<String>) {
    if endpoints.is_empty() || PROBING.swap(true, Ordering::AcqRel) {
        return;
    }
    tokio::spawn(async move {
        let found = probe_all(endpoints).await;
        PROBING.store(false, Ordering::Release);
        let changed = {
            let mut reached = REACHED.lock().unwrap();
            let changed = *reached != found;
            *reached = found;
            changed
        };
        if changed {
            crate::machines::register_soon();
        }
    });
}

async fn probe_all(mut endpoints: Vec<String>) -> BTreeMap<String, bool> {
    endpoints.truncate(MOST_ENDPOINTS);
    let mut checks = tokio::task::JoinSet::new();
    for endpoint in endpoints {
        checks.spawn(async move {
            let mut ok = false;
            for tried in web_ports(&endpoint) {
                if connects(&through_proxy(&tried)).await {
                    ok = true;
                    break;
                }
            }
            (endpoint, ok)
        });
    }
    checks.join_all().await.into_iter().collect()
}

fn web_ports(endpoint: &str) -> Vec<String> {
    match endpoint.strip_suffix(":443") {
        Some(host) => vec![endpoint.to_owned(), format!("{host}:80")],
        None => vec![endpoint.to_owned()],
    }
}

async fn connects(endpoint: &str) -> bool {
    matches!(
        tokio::time::timeout(PROBE_TIMEOUT, tokio::net::TcpStream::connect(endpoint)).await,
        Ok(Ok(_))
    )
}

fn through_proxy(endpoint: &str) -> String {
    let lookup = |name: &str| {
        std::env::var(name)
            .or_else(|_| std::env::var(name.to_uppercase()))
            .ok()
            .filter(|v| !v.trim().is_empty())
    };
    proxied(endpoint, lookup("https_proxy"), lookup("no_proxy"))
}

fn proxied(endpoint: &str, proxy: Option<String>, no_proxy: Option<String>) -> String {
    let Some((host, port)) = endpoint.rsplit_once(':') else {
        return endpoint.to_owned();
    };
    if port != "443" && port != "80" {
        return endpoint.to_owned();
    }
    let bypassed = no_proxy.is_some_and(|list| {
        list.split(',').map(str::trim).any(|entry| {
            let entry = entry.trim_start_matches('.');
            entry == "*"
                || (!entry.is_empty() && (host == entry || host.ends_with(&format!(".{entry}"))))
        })
    });
    match proxy
        .filter(|_| !bypassed)
        .and_then(|p| berth_core::machines::endpoint(&p))
    {
        Some(proxy) => proxy,
        None => endpoint.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_https_endpoint_is_checked_through_the_proxy_unless_bypassed() {
        let proxy = Some("http://proxy.lan:3128".to_owned());
        assert_eq!(
            proxied("github.com:443", proxy.clone(), None),
            "proxy.lan:3128"
        );
        assert_eq!(
            proxied(
                "gitlab.corp:443",
                proxy.clone(),
                Some("localhost, .corp".into())
            ),
            "gitlab.corp:443"
        );
        assert_eq!(proxied("gitlab.corp:22", proxy, None), "gitlab.corp:22");
        assert_eq!(proxied("github.com:443", None, None), "github.com:443");
    }

    #[test]
    fn a_web_host_is_reached_over_plain_http_too() {
        assert_eq!(
            web_ports("gitlab.corp:443"),
            ["gitlab.corp:443", "gitlab.corp:80"]
        );
        assert_eq!(web_ports("gitlab.corp:22"), ["gitlab.corp:22"]);
    }

    #[tokio::test]
    async fn a_listening_port_is_reached_and_a_closed_one_is_not() {
        let open = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open_at = open.local_addr().unwrap().to_string();
        let closed_at = {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap().to_string()
        };
        let found = probe_all(vec![open_at.clone(), closed_at.clone()]).await;
        assert!(found[&open_at]);
        assert!(!found[&closed_at]);
    }
}
