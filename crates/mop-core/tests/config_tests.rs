use mop_core::config::{Config, RegistrationMode, WebhookConfig};

#[test]
fn test_default_config() {
    let cfg = Config::default();
    assert_eq!(cfg.server.bind, "127.0.0.1:8787");
    assert_eq!(cfg.auth.registration, RegistrationMode::FirstUser);
    assert_eq!(cfg.auth.min_password_len, 10);
    assert_eq!(cfg.auth.session_hours, 12);
}

#[test]
fn test_env_override() {
    std::env::set_var("MOP_SERVER_BIND", "0.0.0.0:9000");
    std::env::set_var("MOP_AUTH_REGISTRATION", "open");
    std::env::set_var("MOP_RESOURCES_FAKE", "true");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert_eq!(cfg.server.bind, "0.0.0.0:9000");
    assert_eq!(cfg.auth.registration, RegistrationMode::Open);
    assert!(cfg.resources.fake);

    // Clean up env
    std::env::remove_var("MOP_SERVER_BIND");
    std::env::remove_var("MOP_AUTH_REGISTRATION");
    std::env::remove_var("MOP_RESOURCES_FAKE");
}

#[test]
fn test_notifications_disabled_by_default() {
    let cfg = Config::default();
    assert!(cfg.notifications.webhook.is_none());
}

#[test]
fn test_webhook_validate_accepts_http_https() {
    let ok = WebhookConfig {
        endpoint: "https://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: None,
        bearer_file: None,
    };
    assert!(ok.validate().is_ok());

    let http = WebhookConfig {
        endpoint: "http://127.0.0.1:8080".to_string(),
        topic: Some("mop".to_string()),
        bearer_env: None,
        bearer_file: None,
    };
    assert!(http.validate().is_ok());
}

#[test]
fn test_webhook_validate_rejects_bad_scheme_and_credentials() {
    let bad_scheme = WebhookConfig {
        endpoint: "ftp://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: None,
        bearer_file: None,
    };
    let err = bad_scheme.validate().unwrap_err().to_string();
    assert!(err.contains("http or https"), "got: {err}");

    let with_creds = WebhookConfig {
        endpoint: "https://user:pass@ntfy.example.com".to_string(),
        topic: None,
        bearer_env: None,
        bearer_file: None,
    };
    let err = with_creds.validate().unwrap_err().to_string();
    assert!(err.contains("must not embed URL credentials"), "got: {err}");

    let query = WebhookConfig {
        endpoint: "https://ntfy.example.com/?auth=secret".to_string(),
        topic: None,
        bearer_env: None,
        bearer_file: None,
    };
    let err = query.validate().unwrap_err().to_string();
    assert!(err.contains("query string or fragment"), "got: {err}");
}

#[test]
fn test_webhook_validate_rejects_dual_bearer_sources() {
    let dual = WebhookConfig {
        endpoint: "https://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: Some("MOP_NOTIFY_TOKEN".to_string()),
        bearer_file: Some("/etc/mop/secrets/ntfy-token".into()),
    };
    let err = dual.validate().unwrap_err().to_string();
    assert!(
        err.contains("at most one of bearer_env or bearer_file"),
        "got: {err}"
    );
}

#[test]
fn test_webhook_resolve_bearer_from_env() {
    let var = format!("MOP_TEST_NOTIFY_TOKEN_{}", std::process::id());
    std::env::set_var(&var, "  supersecret  ");
    let cfg = WebhookConfig {
        endpoint: "https://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: Some(var.clone()),
        bearer_file: None,
    };
    let token = cfg.resolve_bearer_token().unwrap();
    assert_eq!(token.as_deref(), Some("supersecret"));
    std::env::remove_var(&var);
}

#[test]
fn test_webhook_resolve_bearer_from_missing_env_fails() {
    let cfg = WebhookConfig {
        endpoint: "https://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: Some("MOP_TEST_NOTIFY_TOKEN_DOES_NOT_EXIST".to_string()),
        bearer_file: None,
    };
    let err = cfg.resolve_bearer_token().unwrap_err().to_string();
    assert!(err.contains("bearer_env"), "got: {err}");
}

#[test]
fn test_webhook_resolve_bearer_none_when_unset() {
    let cfg = WebhookConfig {
        endpoint: "https://ntfy.example.com".to_string(),
        topic: None,
        bearer_env: None,
        bearer_file: None,
    };
    assert_eq!(cfg.resolve_bearer_token().unwrap(), None);
}

#[test]
fn test_parse_config_with_notifications_section() {
    let toml_str = r#"
[server]
bind = "127.0.0.1:8787"

[notifications.webhook]
endpoint = "https://ntfy.example.com"
topic = "ops"
bearer_env = "MOP_NOTIFY_TOKEN"
"#;
    let parsed: Config = toml::from_str(toml_str).unwrap();
    let webhook = parsed.notifications.webhook.unwrap();
    assert_eq!(webhook.endpoint, "https://ntfy.example.com");
    assert_eq!(webhook.topic.as_deref(), Some("ops"));
    assert_eq!(webhook.bearer_env.as_deref(), Some("MOP_NOTIFY_TOKEN"));
}

#[test]
fn test_config_toml_default_still_parses_without_notifications() {
    let cfg = Config::default();
    let content = toml::to_string(&cfg).unwrap();
    let reparsed: Config = toml::from_str(&content).unwrap();
    assert!(reparsed.notifications.webhook.is_none());
}
