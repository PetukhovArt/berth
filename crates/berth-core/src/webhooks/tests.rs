use super::*;

const GITHUB_HOOK: &str = r#"v: 1
name: github-ci
note: receives GitHub workflow events
auth_mode: signature
signature_scheme: github
secret_name: GITHUB_WEBHOOK_SECRET
delivery_id_header: X-GitHub-Delivery
"#;

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn valid_webhook_round_trips_and_defaults_enabled_to_true() {
    let hook = parse_webhook(GITHUB_HOOK, Some("github-ci")).expect("valid");
    assert!(hook.enabled);
    assert_eq!(hook.auth_mode, AuthMode::Signature);
    assert_eq!(hook.signature_scheme, Some(SignatureScheme::Github));
    let again = parse_webhook(&to_yaml(&hook), Some("github-ci")).expect("rendered YAML");
    assert_eq!(again, hook);
    assert_eq!(webhook_version(&again), webhook_version(&hook));
}

#[test]
fn validation_catches_version_name_scheme_secret_and_forbidden_headers() {
    let bad_version = GITHUB_HOOK.replace("v: 1", "v: 2");
    let errs = parse_webhook(&bad_version, Some("github-ci")).unwrap_err();
    assert_eq!(errs[0].path, "v");
    assert_eq!(errs[0].line, 1);

    let wrong_stem = parse_webhook(GITHUB_HOOK, Some("other-name")).unwrap_err();
    assert_eq!(wrong_stem[0].path, "name");
    assert_eq!(wrong_stem[0].line, 2);

    let missing_scheme = r#"v: 1
name: sig-hook
auth_mode: signature
secret_name: MY_SECRET
"#;
    let errs = parse_webhook(missing_scheme, Some("sig-hook")).unwrap_err();
    assert_eq!(errs[0].path, "signature_scheme");

    let forbidden_scheme = r#"v: 1
name: token-hook
auth_mode: token
signature_scheme: github
secret_name: MY_SECRET
"#;
    let errs = parse_webhook(forbidden_scheme, Some("token-hook")).unwrap_err();
    assert_eq!(errs[0].path, "signature_scheme");

    let bad_secret = GITHUB_HOOK.replace("GITHUB_WEBHOOK_SECRET", "KEY=leak");
    let errs = parse_webhook(&bad_secret, Some("github-ci")).unwrap_err();
    assert_eq!(errs[0].path, "secret_name");

    for forbidden in FORBIDDEN_DELIVERY_ID_HEADERS {
        let upper = forbidden.to_ascii_uppercase();
        let text = GITHUB_HOOK.replace("X-GitHub-Delivery", &upper);
        let errs = parse_webhook(&text, Some("github-ci")).unwrap_err();
        assert_eq!(errs.len(), 1, "{forbidden}: {errs:?}");
        assert_eq!(errs[0].path, "delivery_id_header");
        assert!(
            errs[0].message.contains("credential-bearing"),
            "{}",
            errs[0]
        );
    }

    let bad_header_chars = GITHUB_HOOK.replace("X-GitHub-Delivery", "Bad Header");
    let errs = parse_webhook(&bad_header_chars, Some("github-ci")).unwrap_err();
    assert_eq!(errs[0].path, "delivery_id_header");

    let unknown_field = format!("{GITHUB_HOOK}extra_key: 1\n");
    let errs = parse_webhook(&unknown_field, Some("github-ci")).unwrap_err();
    assert!(errs[0].message.contains("extra_key"), "{}", errs[0]);
}

#[test]
fn hmac_sha256_matches_rfc_4231_test_case_2() {
    let digest = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(
        hex_encode(&digest),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[test]
fn verify_delivery_supports_token_url_token_and_all_signature_schemes() {
    let body = br#"{"action":"opened"}"#;
    let secret = "super-secret-value";

    let token_hook = parse_webhook(
        "v: 1\nname: tok\nauth_mode: token\nsecret_name: S\ndelivery_id_header: X-Req-Id\n",
        Some("tok"),
    )
    .unwrap();
    assert_eq!(
        verify_delivery(
            &token_hook,
            secret,
            &[
                ("Authorization", "Bearer super-secret-value"),
                ("x-req-id", "d-1")
            ],
            None,
            body
        ),
        Ok(Some("d-1".to_owned()))
    );
    assert_eq!(
        verify_delivery(
            &token_hook,
            secret,
            &[("X-Berth-Secret", secret)],
            None,
            body
        ),
        Ok(None)
    );
    assert_eq!(
        verify_delivery(
            &token_hook,
            secret,
            &[("Authorization", "Bearer wrong")],
            None,
            body
        ),
        Err(VerifyError::Unauthorized)
    );
    assert_eq!(
        verify_delivery(&token_hook, secret, &[] as &[(&str, &str)], None, body),
        Err(VerifyError::MissingCredentials)
    );

    let url_hook = parse_webhook(
        "v: 1\nname: url\nauth_mode: url_token\nsecret_name: S\n",
        Some("url"),
    )
    .unwrap();
    assert_eq!(
        verify_delivery(
            &url_hook,
            secret,
            &[] as &[(&str, &str)],
            Some(secret),
            body
        ),
        Ok(None)
    );
    assert_eq!(
        verify_delivery(&url_hook, secret, &[] as &[(&str, &str)], Some("bad"), body),
        Err(VerifyError::Unauthorized)
    );
    assert_eq!(
        verify_delivery(&url_hook, secret, &[] as &[(&str, &str)], None, body),
        Err(VerifyError::MissingCredentials)
    );

    let sig_hex = hex_encode(&hmac_sha256(secret.as_bytes(), body));

    let github_hook = parse_webhook(GITHUB_HOOK, Some("github-ci")).unwrap();
    let gh_header = format!("sha256={sig_hex}");
    assert_eq!(
        verify_delivery(
            &github_hook,
            secret,
            &[
                ("X-Hub-Signature-256", gh_header.as_str()),
                ("X-GitHub-Delivery", "gh-42"),
            ],
            None,
            body
        ),
        Ok(Some("gh-42".to_owned()))
    );
    assert_eq!(
        verify_delivery(
            &github_hook,
            secret,
            &[("X-Hub-Signature-256", sig_hex.as_str())],
            None,
            body
        ),
        Err(VerifyError::InvalidSignatureFormat)
    );
    assert_eq!(
        verify_delivery(
            &github_hook,
            secret,
            &[("X-Hub-Signature-256", gh_header.as_str())],
            None,
            b"tampered"
        ),
        Err(VerifyError::Unauthorized)
    );

    let gitlab_hook = parse_webhook(
        "v: 1\nname: gl\nauth_mode: signature\nsignature_scheme: gitlab\nsecret_name: S\ndelivery_id_header: X-Gitlab-Event-UUID\n",
        Some("gl"),
    )
    .unwrap();
    assert_eq!(
        verify_delivery(
            &gitlab_hook,
            secret,
            &[("X-Gitlab-Token", secret), ("X-Gitlab-Event-UUID", "gl-9")],
            None,
            body
        ),
        Ok(Some("gl-9".to_owned()))
    );
    assert_eq!(
        verify_delivery(
            &gitlab_hook,
            secret,
            &[("X-Gitlab-Token", "wrong")],
            None,
            body
        ),
        Err(VerifyError::Unauthorized)
    );

    let sentry_hook = parse_webhook(
        "v: 1\nname: sn\nauth_mode: signature\nsignature_scheme: sentry\nsecret_name: S\n",
        Some("sn"),
    )
    .unwrap();
    assert_eq!(
        verify_delivery(
            &sentry_hook,
            secret,
            &[("Sentry-Hook-Signature", sig_hex.as_str())],
            None,
            body
        ),
        Ok(None)
    );

    let hmac_hook = parse_webhook(
        "v: 1\nname: hm\nauth_mode: signature\nsignature_scheme: hmac_sha256\nsecret_name: S\n",
        Some("hm"),
    )
    .unwrap();
    assert_eq!(
        verify_delivery(
            &hmac_hook,
            secret,
            &[("X-Signature-256", sig_hex.as_str())],
            None,
            body
        ),
        Ok(None)
    );
    assert_eq!(
        verify_delivery(
            &hmac_hook,
            secret,
            &[("X-Signature-256", gh_header.as_str())],
            None,
            body
        ),
        Ok(None)
    );

    let mut disabled = github_hook.clone();
    disabled.enabled = false;
    assert_eq!(
        verify_delivery(
            &disabled,
            secret,
            &[("X-Hub-Signature-256", gh_header.as_str())],
            None,
            body
        ),
        Err(VerifyError::Disabled)
    );
    assert_eq!(
        verify_delivery(
            &github_hook,
            "",
            &[("X-Hub-Signature-256", gh_header.as_str())],
            None,
            body
        ),
        Err(VerifyError::EmptySecret)
    );
}

#[test]
fn the_json_schema_in_docs_matches_the_rust_types() {
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/webhook.schema.json");
    let schema = json_schema();
    if std::env::var_os("BERTH_SCHEMA_BLESS").is_some() {
        std::fs::write(&file, &schema).expect("write the schema");
    }
    let on_disk = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        on_disk == schema,
        "docs/webhook.schema.json is stale: run the test with BERTH_SCHEMA_BLESS=1"
    );
}
