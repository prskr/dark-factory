use std::time::Duration;

use super::*;

const MINIMAL: &str = r#"
[auth]
id = "df-prod"
publicKeys = ["KEY"]

[grpc.tls]
certFile = "/tls/tls.crt"
keyFile = "/tls/tls.key"
"#;

fn parse(toml: &str, env: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let env = env
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()));
    Config::parse(toml, env)
}

fn error(toml: &str) -> String {
    parse(toml, &[]).unwrap_err().to_string()
}

#[test]
fn the_defaults_are_a_plain_webhook_port_and_seven_days_of_retention() {
    let config = parse(MINIMAL, &[]).unwrap();

    assert_eq!(
        config.data_dir.to_str(),
        Some("/var/lib/df-webhook-receiver")
    );
    assert_eq!(config.webhook.listen.to_string(), "0.0.0.0:8080");
    assert_eq!(config.webhook.tls, None, "plain without a setting");
    assert_eq!(config.grpc.listen.to_string(), "0.0.0.0:9443");
    assert_eq!(config.retention.max_age(), Duration::from_hours(168));
    assert_eq!(config.retention.max_bytes, 1 << 30);
    assert_eq!(config.delivery.in_flight, 8);
    assert_eq!(config.rate_limit.per_minute, 600);
    assert!(config.trusted_proxies.is_empty());
}

#[test]
fn environment_variables_override_the_file() {
    let env = [
        ("DF_WEBHOOK_RECEIVER__RATE_LIMIT__PER_MINUTE", "30"),
        ("DF_WEBHOOK_RECEIVER__RETENTION__MAX_AGE", "24h"),
        ("DF_WEBHOOK_RECEIVER__DATA_DIR", "/data"),
        (
            "DF_WEBHOOK_RECEIVER__TRUSTED_PROXIES",
            r#"["10.0.0.0/8", "192.0.2.1"]"#,
        ),
        ("DF_WEBHOOK_RECEIVER__WEBHOOK__TLS__CERT_FILE", "/w.crt"),
        ("DF_WEBHOOK_RECEIVER__WEBHOOK__TLS__KEY_FILE", "/w.key"),
        ("DF_OTHER", "ignored"),
    ];

    let config = parse(MINIMAL, &env).unwrap();

    assert_eq!(config.rate_limit.per_minute, 30);
    assert_eq!(config.retention.max_age(), Duration::from_hours(24));
    assert_eq!(config.data_dir.to_str(), Some("/data"));
    let proxies: Vec<String> = config
        .trusted_proxies
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(proxies, ["10.0.0.0/8", "192.0.2.1/32"]);
    assert_eq!(
        config.webhook.tls,
        Some(Tls::Files {
            cert: "/w.crt".into(),
            key: "/w.key".into()
        })
    );
}

#[test]
fn a_bad_setting_is_named() {
    let auth = "[auth]\nid = \"a\"\npublicKeys = [\"KEY\"]\n";
    let cases = [
        (auth.to_string(), "grpc.tls"),
        (format!("{auth}[grpc.tls]\ncertFile = \"/c\"\n"), "grpc.tls"),
        (format!("{auth}[grpc.tls]\nacme = true\n"), "acme.domains"),
        (
            format!("{auth}[grpc.tls]\nacme = true\n[acme]\ndomains = [\"a.example\"]\n"),
            "webhook.tls.acme",
        ),
        (
            MINIMAL.replace("publicKeys = [\"KEY\"]", "publicKeys = []"),
            "auth.publicKeys",
        ),
        (
            format!("{MINIMAL}[delivery]\ninFlight = 0\n"),
            "delivery.inFlight",
        ),
        (
            format!("{MINIMAL}[retention]\nmaxAge = \"0s\"\n"),
            "retention.maxAge",
        ),
        (
            format!("trustedProxies = [\"nowhere\"]\n{MINIMAL}"),
            "trustedProxies",
        ),
        (format!("{MINIMAL}[rateLimit]\nperMinit = 1\n"), "perMinit"),
    ];
    for (toml, setting) in cases {
        let error = error(&toml);
        assert!(error.contains(setting), "{setting}: {error}");
    }
}

#[test]
fn acme_serves_both_ports_from_the_webhook_ports_challenge() {
    let toml = r#"
[auth]
id = "a"
publicKeys = ["KEY"]
[webhook.tls]
acme = true
[grpc.tls]
acme = true
[acme]
domains = ["hooks.example.org"]
"#;

    let config = parse(toml, &[]).unwrap();

    assert_eq!(config.webhook.tls, Some(Tls::Acme));
    let acme = config.acme.unwrap();
    assert_eq!(
        acme.directory,
        "https://acme-v02.api.letsencrypt.org/directory"
    );
}
