use super::*;

fn env(pairs: &[(&str, &str)]) -> Env {
    Env::new(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
}

#[test]
fn supplied_installation_settings_are_validated_without_echoing_contact_data() {
    let load = |name, value| Config::load(env(&[("SECRET_KEY", "test"), (name, value)]));
    assert!(Config::load(env(&[("SECRET_KEY", "test")])).is_ok());
    for value in ["", "play.test", "/play", "mailto:ops@play.test", "ws://play.test"] {
        assert_eq!(load("PLAY_URL", value).unwrap_err(), ["PLAY_URL: expected an HTTP or HTTPS URL"]);
    }
    assert_eq!(
        load("PLAY_URL", "https://user@play.test").unwrap_err(),
        ["PLAY_URL: credentials are not allowed in a public URL"]
    );
    let config = load("PLAY_URL", "https://play.test:8443/team?lang=en#home").unwrap();
    assert_eq!(config.recording_webhook_url.unwrap().as_str(), "https://play.test:8443/livekit/egress/webhook");
    for value in ["", "user", "ops@local", "a..b@play.test", "a@-play.test", "a@play.t", "a@play.test "] {
        assert_eq!(load("SECURITY_EMAIL", value).unwrap_err(), ["SECURITY_EMAIL: expected an email address"]);
    }
    for value in ["ops+alerts@play.test", "o'neil@my-site.example.org", "A_B@PLAY.TEST"] {
        assert!(load("SECURITY_EMAIL", value).is_ok());
    }
}

#[test]
fn map_authentication_requires_credentials_for_each_enabled_strategy() {
    for (name, value) in [
        ("ENABLE_DIGEST_AUTHENTICATION", "true"),
        ("ENABLE_BASIC_AUTHENTICATION", "1"),
        ("AUTHENTICATION_STRATEGY", "Digest"),
        ("AUTHENTICATION_STRATEGY", "Basic"),
    ] {
        let errors = Config::load(env(&[("SECRET_KEY", "test"), (name, value)])).unwrap_err();
        assert!(errors.iter().any(|e| e.starts_with("AUTHENTICATION_USER:")));
        assert!(errors.iter().any(|e| e.starts_with("AUTHENTICATION_PASSWORD:")));
    }
    for strategy in ["Bearer", "unknown"] {
        assert!(Config::load(env(&[("SECRET_KEY", "test"), ("AUTHENTICATION_STRATEGY", strategy)])).is_err());
    }
}

#[test]
fn cors_distinguishes_unset_wildcard_and_fixed_origins() {
    let load = |value| Config::load(env(&[("SECRET_KEY", "test"), ("ALLOWED_CORS_ORIGIN", value)]));
    assert_eq!(load("*").unwrap().allowed_cors_origin, "*");
    assert_eq!(load("https://play.test:443/").unwrap().allowed_cors_origin, "https://play.test");
    for value in ["", "/play", "https://play.test/path", "http://user@play.test", "https://play.test:bad"] {
        assert!(load(value).unwrap_err()[0].starts_with("ALLOWED_CORS_ORIGIN:"));
    }
}

#[test]
fn admin_paths_require_an_absolute_pusher_origin() {
    let load =
        |base, path| Config::load(env(&[("SECRET_KEY", "test"), ("PUSHER_URL", base), ("ADMIN_API_URL", path)]));
    let config = load("https://play.test/game", "/admin/").unwrap();
    assert_eq!(config.admin_api_url.as_deref(), Some("https://play.test/admin"));
    for (base, path) in [
        ("", "/admin"),
        ("/play", "/admin"),
        ("https://play.test", "//other.test"),
        ("https://play.test", "/admin?x"),
    ] {
        assert!(load(base, path).is_err());
    }
}

#[test]
fn service_urls_are_checked_before_startup() {
    for key in ["ADMIN_API_URL", "POSTHOG_URL", "REPORT_ISSUES_URL"] {
        for value in ["", "https://service.test/path"] {
            Config::load(env(&[("SECRET_KEY", "test"), (key, value)])).unwrap();
        }
        for value in ["not-a-url", "http://host:bad"] {
            let errors = Config::load(env(&[("SECRET_KEY", "test"), (key, value)])).unwrap_err();
            assert!(errors[0].starts_with(key));
        }
    }
    Config::load(env(&[("SECRET_KEY", "test"), ("REPORT_ISSUES_URL", "mailto:help@example.org")])).unwrap();
}

#[test]
fn asset_bases_are_validated_before_starting_the_frontend() {
    let load = |public, internal| {
        Config::load(env(&[("SECRET_KEY", "test"), ("ASSETS_URL", public), ("ASSETS_INTERNAL_URL", internal)]))
    };
    for invalid in
        ["front", "/assets", "file:///front", "https://user@front", "https://front/?a", "http://front/#b"]
    {
        assert!(load(invalid, "").unwrap_err()[0].starts_with("ASSETS_URL:"));
        assert!(load("", invalid).unwrap_err()[0].starts_with("ASSETS_INTERNAL_URL:"));
    }
    let local = load("", "").unwrap();
    assert_eq!(local.assets_url, None);
    assert_eq!(local.assets_internal_url, None);
    let fallback = load("https://cdn.test/static/", "").unwrap();
    assert_eq!(fallback.assets_url.as_deref(), Some("https://cdn.test/static"));
    assert_eq!(fallback.assets_internal_url, fallback.assets_url);
    let split = load("https://cdn.test/", "http://front:8080/").unwrap();
    assert_eq!(split.assets_internal_url.as_deref(), Some("http://front:8080"));
    assert_eq!(split.assets_url.as_deref(), Some("https://cdn.test"));
}

#[test]
fn storage_endpoints_require_absolute_http_urls_without_echoing_invalid_values() {
    for name in ["PUBLIC_MAP_STORAGE_URL", "DIRECT_UPLOAD_URL", "WAM_TEMPLATE_URL", "AWS_URL"] {
        let load = |value| Config::load(env(&[("SECRET_KEY", "test"), (name, value)]));
        for valid in ["", "https://maps.test:8443/map-storage", "http://localhost:9000"] {
            load(valid).unwrap();
        }
        for invalid in ["/maps", "maps.test", "file:///tmp/map", "unknown://private"] {
            assert_eq!(load(invalid).unwrap_err(), [format!("{name}: expected an HTTP or HTTPS URL")]);
        }
    }
}

#[test]
fn a_template_takes_precedence_over_the_collection_list() {
    let load = |template| {
        Config::load(env(&[
            ("SECRET_KEY", "test"),
            ("WAM_TEMPLATE_URL", template),
            ("ENTITY_COLLECTION_URLS", "https://maps.test/one.json,invalid"),
        ]))
    };
    assert_eq!(load("").unwrap_err(), ["ENTITY_COLLECTION_URLS[1]: expected an HTTP or HTTPS URL"]);
    assert!(matches!(load("https://maps.test/template").unwrap().wam_template, WamTemplate::Admin(_)));
    let error = Config::load(env(&[("SECRET_KEY", "test"), ("PUBLIC_MAP_STORAGE_URL", "https://user@maps.test")]))
        .unwrap_err();
    assert_eq!(error, ["PUBLIC_MAP_STORAGE_URL: credentials are not allowed in a public URL"]);
}

#[test]
fn recording_endpoints_are_optional_http_urls() {
    for name in ["LIVEKIT_RECORDING_S3_ENDPOINT", "LIVEKIT_RECORDING_S3_CDN_ENDPOINT"] {
        for value in ["", "http://localhost:9000", "https://cdn.test/recordings"] {
            Config::load(env(&[("SECRET_KEY", "test"), (name, value)])).unwrap();
        }
        for value in ["not-a-url", "file:///tmp/recordings", "https://cdn.test:bad"] {
            let errors = Config::load(env(&[("SECRET_KEY", "test"), (name, value)])).unwrap_err();
            assert_eq!(errors, [format!("{name}: expected an HTTP or HTTPS URL")]);
        }
    }
}

#[test]
fn autologin_accepts_root_relative_paths_and_rejects_malformed_urls() {
    Config::load(env(&[("SECRET_KEY", "test"), ("AUTOLOGIN_URL", "/login")])).unwrap();
    let errors = Config::load(env(&[("SECRET_KEY", "test"), ("AUTOLOGIN_URL", "bad-url")])).unwrap_err();
    assert_eq!(errors, ["AUTOLOGIN_URL: expected an HTTP or HTTPS URL"]);
}

#[test]
fn bbb_url_is_optional_and_validated_before_join() {
    for url in ["", "https://meet.test:8443/bigbluebutton/", "http://localhost:8090"] {
        Config::load(env(&[("SECRET_KEY", "test"), ("BBB_URL", url)])).unwrap();
    }
    for url in ["meet.test", "https://", "file:///tmp/bbb", "http://meet.test:invalid"] {
        let errors = Config::load(env(&[("SECRET_KEY", "test"), ("BBB_URL", url)])).unwrap_err();
        assert_eq!(errors, ["BBB_URL: expected an HTTP or HTTPS URL"]);
    }
}

#[test]
fn map_authentication_validates_every_nonempty_validator_url_at_startup() {
    for invalid in ["/validator", "http://", "ftp://example.test/private-value", "not a URL"] {
        for enabled in ["true", "false"] {
            let errors = Config::load(env(&[
                ("SECRET_KEY", "test"),
                ("ENABLE_BEARER_AUTHENTICATION", enabled),
                ("AUTHENTICATION_TOKEN", "test-token"),
                ("AUTHENTICATION_VALIDATOR_URL", invalid),
            ]))
            .unwrap_err();
            assert_eq!(errors, ["AUTHENTICATION_VALIDATOR_URL: expected an HTTP or HTTPS URL"]);
        }
    }
    for valid in ["https://example.test/verify", "http://localhost:9000/check"] {
        let config = Config::load(env(&[
            ("SECRET_KEY", "test"),
            ("AUTHENTICATION_STRATEGY", "Bearer"),
            ("AUTHENTICATION_VALIDATOR_URL", valid),
        ]))
        .unwrap();
        let bearer = config.map_auth.bearer.unwrap();
        assert_eq!(bearer.validator.unwrap().as_str(), valid);
        assert!(bearer.token.is_none());
    }
}

#[test]
fn map_authentication_debug_reports_enabled_schemes_without_credentials() {
    let config = Config::load(env(&[
        ("SECRET_KEY", "private-secret"),
        ("ENABLE_BASIC_AUTHENTICATION", "true"),
        ("AUTHENTICATION_STRATEGY", "Digest"),
        ("AUTHENTICATION_USER", "private-user"),
        ("AUTHENTICATION_PASSWORD", "private-password"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "private-token"),
        ("AUTHENTICATION_VALIDATOR_URL", "https://example.test/private-url"),
    ]))
    .unwrap();
    let debug = format!("{config:?}");
    assert!(!debug.contains("private-"));
    assert!(debug.contains("MapAuth { basic: true, digest: true, bearer: true }"));
}

#[test]
fn public_urls_cannot_resolve_relative_to_the_current_room() {
    for name in ["PUSHER_URL", "FRONT_URL", "ADMIN_URL", "ICON_URL", "CONTACT_URL"] {
        for value in ["", "/service/", "https://play.test:8443/service/"] {
            Config::load(env(&[("SECRET_KEY", "test"), (name, value)])).unwrap();
        }
        for value in ["service/", "https://play.test:bad"] {
            let errors = Config::load(env(&[("SECRET_KEY", "test"), (name, value)])).unwrap_err();
            assert_eq!(errors, [format!("{name}: expected a URL or a path starting with /")]);
        }
    }
}

#[test]
fn openid_callbacks_require_the_public_pusher_url_for_both_client_aliases() {
    for client in ["OPENID_CLIENT_ID", "OPID_CLIENT_ID"] {
        for missing in [None, Some("")] {
            let mut vars = vec![("SECRET_KEY", "test"), (client, "client")];
            if let Some(value) = missing {
                vars.push(("PUSHER_URL", value));
            }
            assert_eq!(Config::load(env(&vars)).unwrap_err(), ["PUSHER_URL: required"]);
        }
    }
    assert!(Config::load(env(&[("SECRET_KEY", "test"), ("OPENID_CLIENT_ID", "")])).is_ok());
}

#[test]
fn openid_callbacks_keep_the_public_port_and_prefix_despite_legacy_overrides() {
    for key in ["OPENID_CLIENT_REDIRECT_LOGOUT_URL", "OPID_CLIENT_REDIRECT_LOGOUT_URL"] {
        let config = Config::load(env(&[
            ("SECRET_KEY", "test"),
            ("OPID_CLIENT_ID", "client"),
            ("PUSHER_URL", "https://play.test:8443/pusher///"),
            (key, "https://old.test/logout"),
        ]))
        .unwrap();
        let provider = crate::oidc::OidcConfig::from(&config).unwrap();
        assert_eq!(provider.redirect_url, "https://play.test:8443/pusher/openid-callback");
        assert_eq!(provider.redirect_logout_url, "https://play.test:8443/pusher/logout-callback");
    }
}

#[test]
fn defaults_match_the_typescript_services() {
    let c = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(c.http_port, 3000);
    assert_eq!(c.minimum_distance, 64.0);
    assert_eq!(c.group_radius, 48.0);
    assert_eq!(c.max_per_group, 4);
    assert_eq!(c.cpu_overheat_threshold, 80);
    assert_eq!(c.socket_idle_timer, Duration::from_secs(120));
    assert_eq!(c.client_disconnection_retention, Duration::from_secs(30));
    assert_eq!(c.batch, BatchTiming::DEFAULT);
    assert_eq!(c.viewer_budget, None);
    assert_eq!(c.grpc_bind_host, "::");
}

#[test]
fn integer_settings_reject_non_decimal_input_before_startup() {
    for name in [
        "ANALYTICS_FLUSH_INTERVAL_MS",
        "ANALYTICS_TIMEOUT_MS",
        "ANALYTICS_MAX_BATCH_SIZE",
        "ANALYTICS_MAX_QUEUE_SIZE",
        "DRAIN_TIMEOUT_MS",
        "MINIMUM_DISTANCE",
        "GROUP_RADIUS",
        "MAX_PER_GROUP",
        "PUSHER_HTTP_PORT",
        "PUSHER_WS_PORT",
        "REDIS_PORT",
        "SOCKET_IDLE_TIMER",
        "CLIENT_DISCONNECTION_RETENTION_MS",
        "MAX_SIMULTANEOUS_FS_READS",
        "CPU_OVERHEAT_THRESHOLD",
    ] {
        let load = |value: &str| Config::load(env(&[("SECRET_KEY", "s"), (name, value)]));
        for value in ["-1", "+5", " 5", "5 ", "1.5", "NaN", "1e4", "９"] {
            assert!(load(value).is_err_and(|errors| errors.iter().any(|e| e.contains(name))), "{name}={value}");
        }
        assert!(load("").is_ok(), "{name}");
        assert!(load("005").is_ok(), "{name}");
    }
}

#[test]
fn queue_memory_limits_reject_overflow_when_converted_to_bytes() {
    for name in ["SERVER_OUTBOX_BUDGET_MB", "SERVER_RESUME_BUDGET_MB"] {
        let too_large = (usize::MAX / (1024 * 1024) + 1).to_string();
        let result = Config::load(env(&[("SECRET_KEY", "s"), (name, &too_large)]));
        assert!(result.is_err_and(|errors| errors.iter().any(|e| e.contains(name))));
    }
}

#[test]
fn forwarded_settings_are_validated_even_when_the_feature_is_not_active() {
    let load = |name: &str, value: &str| Config::load(env(&[("SECRET_KEY", "s"), (name, value)]));
    for (name, invalid, valid) in [
        ("ENABLE_CHAT", "yes", "0"),
        ("ENABLE_MAP_EDITOR", "TRUE", "true"),
        ("DEFAULT_MICROPHONE_PRIVACY_SETTINGS", "off", "false"),
        ("LIVEKIT_SWITCH_ON_CPU_LIMITATION", "2", "1"),
        ("MAX_USERS_FOR_WEBRTC", "-1", "0"),
        ("S3_MAX_PARALLEL_REQUESTS", "1.2", "2"),
        ("WOKA_SPEED", "+1", "001"),
        ("PROVIDE_DEFAULT_WOKA_NAME", "fixed", "fix-plus-random-numbers"),
        ("PROVIDE_DEFAULT_WOKA_TEXTURE", "fix-plus-random-numbers", "fix"),
        ("OPENID_WOKA_NAME_POLICY", "force", "force_opid"),
        ("OPID_WOKA_NAME_POLICY", "none", "user_input"),
        ("LIVEKIT_PIXEL_DENSITY", "1.", ".5"),
        ("LIVEKIT_PIXEL_DENSITY", "-1", "0"),
        ("LIVEKIT_PIXEL_DENSITY", "1e2", "1.25"),
    ] {
        assert!(load(name, invalid).is_err_and(|errors| errors.iter().any(|e| e.contains(name))), "{name}");
        assert_eq!(load(name, valid).unwrap().raw[name], valid);
        assert_eq!(load(name, "").unwrap().raw[name], "");
    }
}

#[test]
fn json_body_limit_uses_whole_bytes_and_binary_units() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(defaults.json_body_limit, 100 * 1024 * 1024);
    for (value, expected) in [
        ("", 100 * 1024 * 1024),
        ("0", 0),
        ("250", 250),
        ("250B", 250),
        (" 1.5 KB ", 1536),
        ("1.1kb", 1126),
        (".5mb", 524288),
        ("+2gb", 2 << 30),
        ("1TB", 1_u64 << 40),
        ("1pb", 1_u64 << 50),
    ] {
        let config = Config::load(env(&[("SECRET_KEY", "s"), ("BODY_PARSER_JSON_SIZE_LIMIT", value)]));
        if let Ok(size) = usize::try_from(expected) {
            assert_eq!(config.unwrap().json_body_limit, size, "{value}");
        } else {
            assert!(config.is_err());
        }
    }
}

#[test]
fn invalid_json_body_limits_fail_at_startup() {
    for value in [" ", "-1mb", "1mbx", "1.2.3kb", "1e3", "mb", "8pb", "9007199254740992"] {
        let errors = Config::load(env(&[("SECRET_KEY", "s"), ("BODY_PARSER_JSON_SIZE_LIMIT", value)])).unwrap_err();
        assert!(errors.iter().any(|error| error.starts_with("BODY_PARSER_JSON_SIZE_LIMIT:")), "{value}");
    }
}

#[test]
fn storage_concurrency_rejects_zero_and_values_outside_the_shared_integer_range() {
    for key in ["S3_MAX_PARALLEL_REQUESTS", "S3_UPLOAD_CONCURRENCY_LIMIT", "MAX_SIMULTANEOUS_FS_READS"] {
        for value in ["0", "000", "-1", "1.5", "9007199254740992"] {
            let errors = Config::load(env(&[("SECRET_KEY", "s"), (key, value)])).unwrap_err();
            assert!(errors.iter().any(|error| error.starts_with(key)), "{key}={value}");
        }
    }
}

#[test]
fn directory_read_limit_must_fit_a_nonempty_semaphore() {
    let load = |value: &str| Config::load(env(&[("SECRET_KEY", "s"), ("MAX_SIMULTANEOUS_FS_READS", value)]));
    assert_eq!(load("").unwrap().max_simultaneous_fs_reads, 100);
    assert_eq!(load("3").unwrap().max_simultaneous_fs_reads, 3);
    for value in ["0", "-1", "1.5", &usize::MAX.to_string()] {
        assert!(load(value).unwrap_err().iter().any(|error| error.contains("MAX_SIMULTANEOUS_FS_READS")));
    }
}

#[test]
fn cpu_overheat_threshold_accepts_nonnegative_integers() {
    let load = |value: &str| Config::load(env(&[("SECRET_KEY", "s"), ("CPU_OVERHEAT_THRESHOLD", value)]));
    assert_eq!(load("65").unwrap().cpu_overheat_threshold, 65);
    assert_eq!(load("0").unwrap().cpu_overheat_threshold, 0);
    for value in ["-1", "1.5", "invalid"] {
        assert!(load(value).unwrap_err().iter().any(|error| error.contains("CPU_OVERHEAT_THRESHOLD")));
    }
}

#[test]
fn grpc_message_limit_is_shared_with_the_browser() {
    for (raw, expected) in [("", 20 * 1024 * 1024), ("0", 0), ("00128", 128)] {
        let config = Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_MAX_MESSAGE_SIZE", raw)])).unwrap();
        assert_eq!(config.grpc_max_message_size, expected);
        assert_eq!(crate::front::front_env(&config)["GRPC_MAX_MESSAGE_SIZE"], expected);
    }
    assert!(Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_MAX_MESSAGE_SIZE", "-1")])).is_err());
}

#[tokio::test]
async fn room_api_can_listen_on_a_hostname_with_either_setting() {
    for key in ["ROOM_API_BIND_HOST", "GRPC_BIND_HOST"] {
        let config = Config::load(env(&[("SECRET_KEY", "s"), (key, "localhost")])).unwrap();
        let listener = tokio::net::TcpListener::bind((config.grpc_bind_host.as_str(), 0)).await.unwrap();
        assert!(listener.local_addr().unwrap().ip().is_loopback());
        for invalid in ["https://host", "host..test", "-host", "1.2.3.999", "[localhost]"] {
            assert!(Config::load(env(&[("SECRET_KEY", "s"), (key, invalid)])).is_err());
        }
    }
}

#[test]
fn grpc_bind_host_defaults_to_ipv6_unspecified_and_accepts_ipv4_and_brackets() {
    let default = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(default.grpc_bind_host, "::");
    let empty = Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_BIND_HOST", "")])).unwrap();
    assert_eq!(empty.grpc_bind_host, "::");
    let canonical =
        Config::load(env(&[("SECRET_KEY", "s"), ("ROOM_API_BIND_HOST", "[::1]"), ("GRPC_BIND_HOST", "0.0.0.0")]))
            .unwrap();
    assert_eq!(canonical.grpc_bind_host, "::1");
    assert!(Config::load(env(&[("SECRET_KEY", "s"), ("ROOM_API_BIND_HOST", "host:80")])).is_err());
    let bracketed = Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_BIND_HOST", "[::1]")])).unwrap();
    assert_eq!(bracketed.grpc_bind_host, "::1");
    let ipv4 = Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_BIND_HOST", "0.0.0.0")])).unwrap();
    assert_eq!(ipv4.grpc_bind_host, "0.0.0.0");
    assert!(Config::load(env(&[("SECRET_KEY", "s"), ("GRPC_BIND_HOST", "[::1")])).is_err());
}

#[test]
fn admin_socket_byte_limit_defaults_to_one_mib_and_rejects_invalid_settings() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(defaults.admin_ws_max_backpressure_bytes, 1024 * 1024);
    assert!(Config::load(env(&[("SECRET_KEY", "s"), ("PUSHER_ADMIN_WS_MAX_BACKPRESSURE_BYTES", "-1")])).is_err());
}

#[test]
fn resume_store_limits_default_to_unlimited_and_parse_configured_values() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(defaults.resume_store_max_messages, None);
    assert_eq!(defaults.resume_store_max_bytes, None);

    let configured = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("PUSHER_RESUME_STORE_MAX_MESSAGES", "75"),
        ("PUSHER_RESUME_STORE_MAX_BYTES", "2048"),
    ]))
    .unwrap();
    assert_eq!(configured.resume_store_max_messages, Some(75));
    assert_eq!(configured.resume_store_max_bytes, Some(2048));

    let zeros = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("PUSHER_RESUME_STORE_MAX_MESSAGES", "0"),
        ("PUSHER_RESUME_STORE_MAX_BYTES", "0"),
    ]))
    .unwrap();
    assert_eq!(zeros.resume_store_max_messages, None);
    assert_eq!(zeros.resume_store_max_bytes, None);
}

#[test]
fn digit_settings_accept_digits_and_saturate_overflow() {
    let mut empty = env(&[("LIMIT", "")]);
    assert_eq!(empty.saturating_digits("LIMIT", 42), 42);
    assert!(empty.errors.is_empty());

    for (value, expected) in [
        ("0", 0),
        ("007", 7),
        ("18446744073709551615", u64::MAX),
        ("18446744073709551616", u64::MAX),
        ("999999999999999999999999999999", u64::MAX),
    ] {
        let mut input = env(&[("LIMIT", value)]);
        assert_eq!(input.saturating_digits("LIMIT", 42), expected, "input {value}");
        assert!(input.errors.is_empty(), "input {value}: {:?}", input.errors);
    }
}

#[test]
fn digit_settings_reject_non_ascii_digit_strings() {
    for value in [" 5", "+5", "-1", "1.5", "1e3", "abc", "５"] {
        let mut input = env(&[("PUSHER_BATCH_INTERVAL_MS", value)]);
        assert_eq!(input.saturating_digits("PUSHER_BATCH_INTERVAL_MS", 100), 100);
        assert_eq!(input.errors, ["PUSHER_BATCH_INTERVAL_MS: expected ASCII digits"], "input {value}");
    }
}

#[test]
fn slice_a_settings_use_defaults_and_apply_typed_bounds() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(defaults.batch, BatchTiming::DEFAULT);
    assert_eq!(defaults.viewer_budget, None);

    let configured = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("PUSHER_VIEWER_BUDGET_ENABLED", "1"),
        ("PUSHER_VIEWER_FULL_RATE_PEERS", "500"),
        ("PUSHER_VIEWER_MAX_PEERS", "400"),
        ("PUSHER_BATCH_INTERVAL_MS", "100"),
        ("PUSHER_BATCH_EARLY_FLUSH_MS", "500"),
    ]))
    .unwrap();
    let limits = configured.viewer_budget.unwrap();
    assert_eq!(limits.full_rate_peers(), 400);
    assert_eq!(limits.max_peers(), 400);
    assert_eq!(configured.batch.interval_ms(), 100);
    assert_eq!(configured.batch.early_flush_ms(), 100);
}

#[test]
fn slice_a_limits_are_validated_when_viewer_budget_is_disabled() {
    let errors = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("PUSHER_VIEWER_BUDGET_ENABLED", "false"),
        ("PUSHER_VIEWER_MAX_PEERS", " 5"),
        ("PUSHER_BATCH_INTERVAL_MS", "+5"),
    ]))
    .unwrap_err();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().any(|error| error.starts_with("PUSHER_VIEWER_MAX_PEERS:")));
    assert!(errors.iter().any(|error| error.starts_with("PUSHER_BATCH_INTERVAL_MS:")));
}

#[test]
fn invalid_values_are_all_reported() {
    let errors = Config::load(env(&[("PUSHER_HTTP_PORT", "abc"), ("DISABLE_ANONYMOUS", "yes")])).unwrap_err();
    assert_eq!(errors.len(), 3, "{errors:?}"); // + missing SECRET_KEY
}

#[test]
fn local_admin_room_metadata_defaults_to_empty_and_rejects_invalid_schemas() {
    let empty = Config::load(env(&[("SECRET_KEY", "s"), ("LOCAL_ADMIN_ROOM_METADATA", "  ")])).unwrap();
    assert!(empty.local_admin_room_metadata.is_empty());

    let valid = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("LOCAL_ADMIN_ROOM_METADATA", r#"{"/room.json":{"arbitrary":[1,{"nested":true}]}}"#),
    ]))
    .unwrap();
    assert_eq!(
        valid.local_admin_room_metadata.get("/room.json"),
        Some(&serde_json::json!({"arbitrary":[1,{"nested":true}]}))
    );

    for value in
        ["{", "[]", r#"{"/room.json":[]}"#, r#"{"/room.json?token=x":{"x":true}}"#, r#"{"room.json":{"x":true}}"#]
    {
        let errors = Config::load(env(&[("SECRET_KEY", "s"), ("LOCAL_ADMIN_ROOM_METADATA", value)])).unwrap_err();
        assert!(errors.iter().any(|error| error.starts_with("LOCAL_ADMIN_ROOM_METADATA:")), "{errors:?}");
    }
}

#[test]
fn posthog_replay_settings_validate_boolean_and_fall_back_for_invalid_rates() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert!(!defaults.posthog_replay_enabled);
    assert_eq!(defaults.posthog_replay_sample_rate, 0.1);

    let configured = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("POSTHOG_REPLAY_ENABLED", "1"),
        ("POSTHOG_REPLAY_SAMPLE_RATE", "0.75"),
    ]))
    .unwrap();
    assert!(configured.posthog_replay_enabled);
    assert_eq!(configured.posthog_replay_sample_rate, 0.75);

    let zero = Config::load(env(&[("SECRET_KEY", "s"), ("POSTHOG_REPLAY_SAMPLE_RATE", " ")])).unwrap();
    assert_eq!(zero.posthog_replay_sample_rate, 0.0);
    let invalid = Config::load(env(&[("SECRET_KEY", "s"), ("POSTHOG_REPLAY_SAMPLE_RATE", "1.1")])).unwrap();
    assert_eq!(invalid.posthog_replay_sample_rate, 0.1);
    assert!(Config::load(env(&[("SECRET_KEY", "s"), ("POSTHOG_REPLAY_ENABLED", "yes")])).is_err());
}

#[test]
fn desktop_policy_accepts_empty_settings_and_orders_stable_releases_numerically() {
    for (recommended, minimum, url) in [
        ("", "", ""),
        ("", "", "https://downloads.example.org/desktop"),
        ("1.10.0", "1.9.2", "https://downloads.example.org/desktop"),
        ("0.0.0", "0.0.0", "https://downloads.example.org/desktop"),
        ("1.18446744073709551616.0", "1.18446744073709551615.0", "https://downloads.example.org/desktop"),
    ] {
        let config = Config::load(env(&[
            ("SECRET_KEY", "s"),
            ("DESKTOP_APP_RECOMMENDED_VERSION", recommended),
            ("DESKTOP_APP_MINIMUM_VERSION", minimum),
            ("DESKTOP_APP_DOWNLOAD_URL", url),
        ]))
        .unwrap();
        let page = crate::front::front_env(&config);
        for (name, value) in [
            ("DESKTOP_APP_RECOMMENDED_VERSION", recommended),
            ("DESKTOP_APP_MINIMUM_VERSION", minimum),
            ("DESKTOP_APP_DOWNLOAD_URL", url),
        ] {
            assert_eq!(page.get(name).and_then(|v| v.as_str()), (!value.is_empty()).then_some(value));
        }
    }
}

#[test]
fn desktop_policy_rejects_invalid_pins_and_download_urls_without_echoing_credentials() {
    const URL: &str = "https://downloads.example.org/desktop";
    for (recommended, minimum, url, field) in [
        ("1.3.0", "", "", "DESKTOP_APP_DOWNLOAD_URL"),
        ("", "1.2.0", "", "DESKTOP_APP_DOWNLOAD_URL"),
        ("1.3", "", URL, "DESKTOP_APP_RECOMMENDED_VERSION"),
        ("1.3.0-beta.1", "", URL, "DESKTOP_APP_RECOMMENDED_VERSION"),
        ("", "1.02.0", URL, "DESKTOP_APP_MINIMUM_VERSION"),
        ("1.9.2", "1.10.0", URL, "DESKTOP_APP_RECOMMENDED_VERSION"),
        ("", "", "http://downloads.example.org", "DESKTOP_APP_DOWNLOAD_URL"),
        ("", "", "https://user:fixture@downloads.example.org", "DESKTOP_APP_DOWNLOAD_URL"),
    ] {
        let errors = Config::load(env(&[
            ("SECRET_KEY", "s"),
            ("DESKTOP_APP_RECOMMENDED_VERSION", recommended),
            ("DESKTOP_APP_MINIMUM_VERSION", minimum),
            ("DESKTOP_APP_DOWNLOAD_URL", url),
        ]))
        .unwrap_err();
        assert!(errors.iter().any(|error| error.starts_with(field)), "{errors:?}");
        assert!(errors.iter().all(|error| !error.contains("fixture")));
    }
}

#[test]
fn the_app_and_onboarding_settings_are_read_as_the_pusher_reads_them() {
    let load = |vars: &[(&str, &str)]| Config::load(env(&[&[("SECRET_KEY", "s")][..], vars].concat()));
    let c = load(&[]).unwrap();
    assert_eq!((c.bypass_app, c.onboarding_start_delay, c.onboarding_url), (false, 30, None));
    // BYPASS_APP ?? BYPASS_PWA ?? false, where an empty BYPASS_APP is false, not unset.
    for (app, pwa, expected) in [(None, "true", true), (Some(""), "true", false), (Some("1"), "false", true)] {
        let vars: Vec<_> = app.map(|a| ("BYPASS_APP", a)).into_iter().chain([("BYPASS_PWA", pwa)]).collect();
        assert_eq!(load(&vars).unwrap().bypass_app, expected, "{vars:?}");
    }
    let c = load(&[("ONBOARDING_START_DELAY", "5"), ("ONBOARDING_URL", "/onboarding.json")]).unwrap();
    assert_eq!((c.onboarding_start_delay, c.onboarding_url.as_deref()), (5, Some("/onboarding.json")));
    let c = load(&[("ONBOARDING_START_DELAY", ""), ("ONBOARDING_URL", "https://cdn.test/o.json")]).unwrap();
    assert_eq!((c.onboarding_start_delay, c.onboarding_url.as_deref()), (30, Some("https://cdn.test/o.json")));
    // What the pusher refuses at startup.
    for (k, v) in [
        ("BYPASS_APP", "yes"),
        ("BYPASS_PWA", "no"),
        ("ONBOARDING_START_DELAY", "1.5"),
        ("ONBOARDING_START_DELAY", "-1"),
        ("ONBOARDING_URL", "cdn.test/o.json"),
    ] {
        assert_eq!(load(&[(k, v)]).unwrap_err().len(), 1, "{k}={v}");
    }
}

#[test]
fn prometheus_on_the_http_port_means_the_main_listener() {
    let c = Config::load(env(&[("SECRET_KEY", "s"), ("PROMETHEUS_PORT", "3000")])).unwrap();
    assert_eq!(c.prometheus_port, 0);
}

#[test]
fn typed_server_http_and_openapi_settings_parse_and_default() {
    let defaults = Config::load(env(&[("SECRET_KEY", "s")])).unwrap();
    assert_eq!(defaults.room_api_port, 50051);
    assert_eq!(defaults.drain_timeout_ms, 20_000);
    assert_eq!(defaults.allowed_cors_origin, "");
    assert!(!defaults.enable_openapi_endpoint);
    assert_eq!(defaults.admin_url, None);

    let configured = Config::load(env(&[
        ("SECRET_KEY", "s"),
        ("ROOM_API_PORT", "50052"),
        ("DRAIN_TIMEOUT_MS", "5000"),
        ("ALLOWED_CORS_ORIGIN", "https://play.example.com"),
        ("ENABLE_OPENAPI_ENDPOINT", "true"),
        ("ADMIN_URL", "https://admin.example.com"),
    ]))
    .unwrap();
    assert_eq!(configured.room_api_port, 50052);
    assert_eq!(configured.drain_timeout_ms, 5000);
    assert_eq!(configured.allowed_cors_origin, "https://play.example.com");
    assert!(configured.enable_openapi_endpoint);
    assert_eq!(configured.admin_url.as_deref(), Some("https://admin.example.com"));
}
