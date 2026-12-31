use serde_json::{Map, Value};

use super::redact::redact_diagnostic;

pub fn sanitize_posthog_exception(event: &Value) -> Value {
    if event.get("event").and_then(Value::as_str) != Some("$exception") {
        return event.clone();
    }

    let mut output = Map::new();
    output.insert("event".into(), Value::String("$exception".into()));
    for key in ["distinct_id", "timestamp", "uuid"] {
        if let Some(value) = event.get(key).and_then(Value::as_str) {
            output.insert(key.into(), Value::String(value.into()));
        }
    }
    if let Some(properties) = event.get("properties").and_then(Value::as_object) {
        output.insert("properties".into(), sanitize_exception_properties(properties));
    }
    Value::Object(output)
}

fn sanitize_exception_properties(properties: &Map<String, Value>) -> Value {
    let mut output = Map::new();
    for key in ["$exception_level", "service", "environment", "release", "trace_id", "entryPoint"] {
        if let Some(value) = properties.get(key).and_then(Value::as_str) {
            output.insert(key.into(), Value::String(redact_diagnostic(value)));
        }
    }
    if let Some(value) = properties.get("$process_person_profile").and_then(Value::as_bool) {
        output.insert("$process_person_profile".into(), Value::Bool(value));
    }
    if let Some(exceptions) = properties.get("$exception_list").and_then(Value::as_array) {
        let exceptions = exceptions.iter().filter_map(sanitize_exception).collect();
        output.insert("$exception_list".into(), Value::Array(exceptions));
    }
    Value::Object(output)
}

fn sanitize_exception(exception: &Value) -> Option<Value> {
    let exception = exception.as_object()?;
    let mut output = Map::new();
    for key in ["type", "value"] {
        if let Some(value) = exception.get(key).and_then(Value::as_str) {
            output.insert(key.into(), Value::String(redact_diagnostic(value)));
        }
    }
    if let Some(mechanism) = exception.get("mechanism").and_then(Value::as_object) {
        let mut safe = Map::new();
        for key in ["type", "source"] {
            if let Some(value) = mechanism.get(key).and_then(Value::as_str) {
                safe.insert(key.into(), Value::String(redact_diagnostic(value)));
            }
        }
        for key in ["handled", "synthetic", "is_exception_group"] {
            if let Some(value) = mechanism.get(key).and_then(Value::as_bool) {
                safe.insert(key.into(), Value::Bool(value));
            }
        }
        for key in ["exception_id", "parent_id"] {
            if let Some(value) = mechanism.get(key).filter(|value| value.is_number()) {
                safe.insert(key.into(), value.clone());
            }
        }
        if !safe.is_empty() {
            output.insert("mechanism".into(), Value::Object(safe));
        }
    }
    if let Some(stacktrace) = exception.get("stacktrace").and_then(Value::as_object) {
        let mut safe = Map::new();
        if let Some(value) = stacktrace.get("type").and_then(Value::as_str) {
            safe.insert("type".into(), Value::String(redact_diagnostic(value)));
        }
        if let Some(frames) = stacktrace.get("frames").and_then(Value::as_array) {
            safe.insert("frames".into(), Value::Array(frames.iter().filter_map(sanitize_frame).collect()));
        }
        output.insert("stacktrace".into(), Value::Object(safe));
    }
    Some(Value::Object(output))
}

fn sanitize_frame(frame: &Value) -> Option<Value> {
    let frame = frame.as_object()?;
    let mut output = Map::new();
    for key in ["filename", "function", "module", "platform", "chunk_id"] {
        if let Some(value) = frame.get(key).and_then(Value::as_str) {
            output.insert(key.into(), Value::String(redact_diagnostic(value)));
        }
    }
    for key in ["lineno", "colno"] {
        if let Some(value) = frame.get(key).filter(|value| value.is_number()) {
            output.insert(key.into(), value.clone());
        }
    }
    if let Some(value) = frame.get("in_app").and_then(Value::as_bool) {
        output.insert("in_app".into(), Value::Bool(value));
    }
    Some(Value::Object(output))
}

#[cfg(test)]
mod tests {
    use super::sanitize_posthog_exception;
    use serde_json::{Value, json};

    #[test]
    fn posthog_exception_projection_drops_unknown_fields_and_redacts_diagnostics() {
        let input = json!({
            "event": "$exception",
            "distinct_id": "fresh-id",
            "timestamp": "2026-12-07T00:00:00.000Z",
            "uuid": "event-id",
            "unapproved_top_level": "drop me",
            "properties": {
                "$exception_level": "error",
                "$process_person_profile": false,
                "service": "pusher",
                "environment": "production",
                "release": "r1",
                "trace_id": "trace-id",
                "entryPoint": "pusher.error",
                "unapproved_property": "drop me",
                "$exception_list": [{
                    "type": "Error",
                    "value": "failed https://example.test/path?token=private#fragment Bearer abc.def alice@example.test password=secret Authorization: Bearer auth-secret Cookie: cookie-secret eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1In0.signature token=token-secret secret=secret-value api_key=api-secret",
                    "mechanism": {"type": "generic", "handled": false, "unapproved": "drop me"},
                    "stacktrace": {"type": "raw", "frames": [{
                        "filename": "src/main.rs",
                        "function": "run",
                        "module": "wa_server",
                        "lineno": 42,
                        "colno": 3,
                        "in_app": true,
                        "platform": "native",
                        "chunk_id": "chunk-a",
                        "locals": {"password": "secret"}
                    }], "unapproved": "drop me"},
                    "unapproved_exception_field": "drop me"
                }]
            }
        });

        let sanitized = sanitize_posthog_exception(&input);
        assert_eq!(sanitized["event"], "$exception");
        assert!(sanitized.get("unapproved_top_level").is_none());
        assert!(sanitized["properties"].get("unapproved_property").is_none());
        let exception = &sanitized["properties"]["$exception_list"][0];
        assert!(exception.get("unapproved_exception_field").is_none());
        assert!(exception["mechanism"].get("unapproved").is_none());
        assert!(exception["stacktrace"].get("unapproved").is_none());
        assert!(exception["stacktrace"]["frames"][0].get("locals").is_none());
        assert_eq!(exception["stacktrace"]["frames"][0]["lineno"], 42);
        let value = exception["value"].as_str().expect("sanitized message");
        for secret in [
            "private",
            "fragment",
            "abc.def",
            "alice@example.test",
            "password=secret",
            "auth-secret",
            "cookie-secret",
            "eyJhbGciOiJIUzI1NiJ9",
            "token-secret",
            "secret-value",
            "api-secret",
        ] {
            assert!(!value.contains(secret), "diagnostic leaked {secret}: {value}");
        }
    }

    #[test]
    fn non_exception_posthog_events_pass_through_unchanged() {
        let event: Value = json!({
            "event": "ordinary-event",
            "properties": {"arbitrary": {"value": "unchanged"}}
        });
        assert_eq!(sanitize_posthog_exception(&event), event);
    }
}
