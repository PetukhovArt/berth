use anyhow::{bail, Context, Result};
use berth_hub::mock::{MockIssuer, MockUser};

struct Args {
    port: u16,
    client_id: String,
    secret: String,
    subject: String,
    groups: Vec<String>,
}

fn args() -> Result<Args> {
    let mut parsed = Args {
        port: 5556,
        client_id: "berth-hub".into(),
        secret: "mock-client-secret".into(),
        subject: "ann".into(),
        groups: Vec::new(),
    };
    let mut raw = std::env::args().skip(1);
    while let Some(flag) = raw.next() {
        let value = raw
            .next()
            .with_context(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--port" => parsed.port = value.parse()?,
            "--client-id" => parsed.client_id = value,
            "--secret" => parsed.secret = value,
            "--subject" => parsed.subject = value,
            "--groups" => parsed.groups = value.split(',').map(str::to_string).collect(),
            other => bail!(
                "unknown flag {other}: --port, --client-id, --secret, --subject, --groups a,b"
            ),
        }
    }
    Ok(parsed)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = args()?;
    let issuer = MockIssuer::start_on(args.port, &args.client_id, &args.secret).await?;
    let groups: Vec<&str> = args.groups.iter().map(String::as_str).collect();
    issuer.sign_in_as(MockUser::named(&args.subject).in_groups(&groups));
    println!(
        "{}",
        serde_json::json!({
            "issuer": issuer.url,
            "client_id": args.client_id,
            "client_secret": args.secret,
            "signs_in": args.subject,
            "groups": args.groups,
        })
    );
    tokio::signal::ctrl_c().await?;
    Ok(())
}
