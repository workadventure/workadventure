use std::sync::Arc;

use serde_json::{Value, json};

use crate::config::Config;

pub fn default_meta() -> Value {
    json!({
        "title": "WorkAdventure",
        "description": "Organize your online event in WorkAdventure to recreate spontaneous social interactions. Connect, collaborate and have fun with your teammates and attendees.",
        "author": "WorkAdventure team",
        "provider": "WorkAdventure",
        "favIcons": [{"rel": "icon", "sizes": "512x512", "src": "/static/images/favicons/favicon-512x512.svg"}],
        "manifestIcons": [{"src": "/static/images/favicons/icon-512x512.png", "sizes": "512x512", "type": "image/png"}],
        "appName": "WorkAdventure",
        "shortAppName": "WA",
        "themeColor": "#1B2A41",
        "cardImage": "https://workadventu.re/images/general/logo-og.png",
    })
}

/// FRONT_ENVIRONMENT_VARIABLES: the `window.env` of the page.
pub fn front_env(c: &Config) -> Value {
    let raw = |k: &str| c.raw.get(k).cloned();
    let s = |k: &str| c.raw.get(k).filter(|v| !v.is_empty()).cloned();
    let opt_b = |k: &str| match c.raw.get(k).map(String::as_str) {
        Some("true" | "1") => Some(true),
        Some("false" | "0") => Some(false),
        _ => None,
    };
    let b = |k: &str, d: bool| opt_b(k).unwrap_or(d);
    let n = |k: &str, d: f64| s(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(d);
    let mut env = json!({
        "DESKTOP_APP_RECOMMENDED_VERSION": s("DESKTOP_APP_RECOMMENDED_VERSION"),
        "DESKTOP_APP_MINIMUM_VERSION": s("DESKTOP_APP_MINIMUM_VERSION"),
        "DESKTOP_APP_DOWNLOAD_URL": s("DESKTOP_APP_DOWNLOAD_URL"),
        "DEBUG_MODE": b("DEBUG_MODE", false),
        "PUSHER_URL": c.pusher_url,
        "FRONT_URL": c.front_url,
        "ADMIN_URL": raw("ADMIN_URL"),
        "ICON_URL": raw("ICON_URL").unwrap_or_default(),
        "SKIP_RENDER_OPTIMIZATIONS": b("SKIP_RENDER_OPTIMIZATIONS", false),
        "JITSI_URL": raw("JITSI_URL"),
        "JITSI_PRIVATE_MODE": b("JITSI_PRIVATE_MODE", false),
        "ENABLE_MAP_EDITOR": b("ENABLE_MAP_EDITOR", false),
        "PUBLIC_MAP_STORAGE_PREFIX": s("PUBLIC_MAP_STORAGE_URL")
            .and_then(|url| reqwest::Url::parse(&url).ok())
            .map(|url| url.path().to_owned()),
        "MAX_USERNAME_LENGTH": n("MAX_USERNAME_LENGTH", 10.0),
        "MAX_PER_GROUP": c.max_per_group,
        "MAX_DISPLAYED_VIDEOS": n("MAX_DISPLAYED_VIDEOS", 16.0),
        "LIVEKIT_PIXEL_DENSITY": n("LIVEKIT_PIXEL_DENSITY", 2.0 / 3.0),
        "CONTACT_URL": raw("CONTACT_URL"),
        "POSTHOG_API_KEY": raw("POSTHOG_API_KEY"),
        "POSTHOG_URL": raw("POSTHOG_URL"),
        "DISABLE_ANONYMOUS": c.disable_anonymous,
        "ENABLE_OPENID": s("OPENID_CLIENT_ID").is_some() || s("OPID_CLIENT_ID").is_some(),
        // MenuStore checks whether the legacy key exists, including an explicit empty value.
        "OPID_PROFILE_SCREEN_PROVIDER": s("OPENID_PROFILE_SCREEN_PROVIDER").or_else(|| raw("OPID_PROFILE_SCREEN_PROVIDER")),
        "OPID_WOKA_NAME_POLICY": s("OPENID_WOKA_NAME_POLICY").or_else(|| s("OPID_WOKA_NAME_POLICY")).unwrap_or_else(|| "user_input".into()),
        "ENABLE_CHAT_UPLOAD": b("ENABLE_CHAT_UPLOAD", true),
        "FALLBACK_LOCALE": raw("FALLBACK_LOCALE"),
        "ENABLE_REPORT_ISSUES_MENU": b("ENABLE_REPORT_ISSUES_MENU", false),
        "REPORT_ISSUES_URL": raw("REPORT_ISSUES_URL"),
        "CLIENT_DISCONNECTION_RETENTION_MS": c.client_disconnection_retention.as_millis() as u64,
        "SENTRY_DSN_FRONT": raw("SENTRY_DSN_FRONT"),
        "SENTRY_DSN_PUSHER": raw("SENTRY_DSN_PUSHER"),
        "SENTRY_ENVIRONMENT": raw("SENTRY_ENVIRONMENT"),
        "SENTRY_RELEASE": raw("SENTRY_RELEASE"),
        "SENTRY_TRACES_SAMPLE_RATE": n("SENTRY_TRACES_SAMPLE_RATE", 0.1),
        "WOKA_SPEED": n("WOKA_SPEED", 9.0),
        "KLAXOON_ENABLED": b("KLAXOON_ENABLED", false),
        "KLAXOON_CLIENT_ID": raw("KLAXOON_CLIENT_ID"),
        "YOUTUBE_ENABLED": b("YOUTUBE_ENABLED", false),
        "GOOGLE_DRIVE_ENABLED": b("GOOGLE_DRIVE_ENABLED", false),
        "GOOGLE_DOCS_ENABLED": b("GOOGLE_DOCS_ENABLED", false),
        "GOOGLE_SHEETS_ENABLED": b("GOOGLE_SHEETS_ENABLED", false),
        "GOOGLE_SLIDES_ENABLED": b("GOOGLE_SLIDES_ENABLED", false),
        "ERASER_ENABLED": b("ERASER_ENABLED", false),
        "EXCALIDRAW_ENABLED": b("EXCALIDRAW_ENABLED", false),
        "EXCALIDRAW_DOMAINS": s("EXCALIDRAW_DOMAINS").map_or(vec![], |v| v.split(',').map(str::to_owned).collect::<Vec<_>>()),
        "CARDS_ENABLED": b("CARDS_ENABLED", false),
        "TLDRAW_ENABLED": b("TLDRAW_ENABLED", false),
        "MINIMUM_DISTANCE": c.minimum_distance,
        "GOOGLE_DRIVE_PICKER_CLIENT_ID": raw("GOOGLE_DRIVE_PICKER_CLIENT_ID"),
        "GOOGLE_DRIVE_PICKER_APP_ID": raw("GOOGLE_DRIVE_PICKER_APP_ID"),
        "EMBEDLY_KEY": raw("EMBEDLY_KEY"),
        "MATRIX_PUBLIC_URI": raw("MATRIX_PUBLIC_URI"),
        "ENABLE_CHAT": b("ENABLE_CHAT", true),
        "ENABLE_CHAT_ONLINE_LIST": b("ENABLE_CHAT_ONLINE_LIST", true),
        "ENABLE_CHAT_DISCONNECTED_LIST": b("ENABLE_CHAT_DISCONNECTED_LIST", true),
        "MATRIX_ADMIN_USER": raw("MATRIX_ADMIN_USER"),
        "MATRIX_DOMAIN": raw("MATRIX_DOMAIN"),
        "ENABLE_SAY": b("ENABLE_SAY", true),
        "ENABLE_ISSUE_REPORT": b("ENABLE_ISSUE_REPORT", true),
        "PROXIMITY_FILE_TRANSFER_MAX_USERS": n("PROXIMITY_FILE_TRANSFER_MAX_USERS", 10.0),
        "GRPC_MAX_MESSAGE_SIZE": n("GRPC_MAX_MESSAGE_SIZE", 20.0 * 1024.0 * 1024.0),
        "TURN_CREDENTIALS_RENEWAL_TIME": n("TURN_CREDENTIALS_RENEWAL_TIME", 3_600_000.0),
        "DEFAULT_WOKA_NAME": raw("DEFAULT_WOKA_NAME").unwrap_or_default(),
        "DEFAULT_WOKA_TEXTURE": raw("DEFAULT_WOKA_TEXTURE").unwrap_or_default(),
        "SKIP_CAMERA_PAGE": b("SKIP_CAMERA_PAGE", false),
        "BYPASS_APP": c.bypass_app,
        "PROVIDE_DEFAULT_WOKA_NAME": s("PROVIDE_DEFAULT_WOKA_NAME"),
        "PROVIDE_DEFAULT_WOKA_TEXTURE": s("PROVIDE_DEFAULT_WOKA_TEXTURE"),
        "ENABLE_TUTORIAL": b("ENABLE_TUTORIAL", true),
        "ONBOARDING_START_DELAY": c.onboarding_start_delay,
    });
    // JSON.stringify leaves undefined keys out; integral numbers print without ".0".
    let obj = env.as_object_mut().expect("object literal");
    obj.retain(|_, v| !v.is_null());
    for v in obj.values_mut() {
        if let Some(f) = v.as_f64()
            && f.fract() == 0.0
            && f.abs() < 9e15
        {
            *v = json!(f as i64);
        }
    }
    env
}

// HTML parses script boundaries before JavaScript interprets the JSON strings.
fn inline_script(source: String) -> String {
    if source.contains('<') { source.replace('<', r"\u003c") } else { source }
}

fn page_script(c: &Config, capabilities: Option<&Value>) -> String {
    let local = json!({"api/woka/list": "v1", "api/companion/list": "v1"});
    inline_script(format!("window.env = {}\nwindow.capabilities = {}", front_env(c), capabilities.unwrap_or(&local)))
}

pub fn script(config: &Config, capabilities: Option<&Value>) -> Arc<str> {
    page_script(config, capabilities).into()
}

pub(super) fn posthog_browser_context(config: &Config) -> String {
    let environment = config
        .raw
        .get("OBSERVABILITY_ENVIRONMENT")
        .filter(|value| !value.is_empty())
        .or_else(|| config.raw.get("NODE_ENV").filter(|value| !value.is_empty()))
        .map(String::as_str)
        .unwrap_or("development");
    let release = config
        .raw
        .get("OBSERVABILITY_RELEASE")
        .filter(|value| !value.is_empty())
        .map(String::as_str)
        .unwrap_or("unknown");
    let service = serde_json::to_string("browser").expect("serializing a string cannot fail");
    let environment = serde_json::to_string(environment).expect("serializing a string cannot fail");
    let release = serde_json::to_string(release).expect("serializing a string cannot fail");
    let serialized = format!(r#"{{"service":{service},"environment":{environment},"release":{release}}}"#);
    inline_script(serialized)
}

/// GenerateCustomColors.getStringPalette: `chroma.scale(["white", color, "black"]).colors(12)` as HSL CSS
/// variables, 50 and 100 to 900 (500 unsuffixed). Empty for no colour or an unreadable one.
pub fn string_palette(hex: Option<&str>, prefix: &str) -> String {
    let Some(rgb) = hex.and_then(parse_hex) else { return String::new() };
    let lerp = |a: [f64; 3], b: [f64; 3], t: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    let colors: Vec<[f64; 3]> = (0..12)
        .map(|i| {
            let t = f64::from(i) / 11.0;
            let c = if t <= 0.5 { lerp([255.0; 3], rgb, t * 2.0) } else { lerp(rgb, [0.0; 3], (t - 0.5) * 2.0) };
            // colors(12, "hex"): each channel rounded to a byte.
            c.map(|v| v.round().clamp(0.0, 255.0))
        })
        .collect();
    let mut out = format!("--{prefix}-50: {};\n", hsl(colors[1]));
    // The pusher's float loop: 0.1, 0.2 … 0.8999…, 0.5 unsuffixed.
    let mut i = 0.1f64;
    while i < 0.9 {
        let step = if i == 0.5 { String::new() } else { format!("-{}", (i * 1000.0).round()) };
        out.push_str(&format!("--{prefix}{step}: {};\n", hsl(colors[(i * 10.0).round() as usize])));
        i += 0.1;
    }
    out
}

fn parse_hex(s: &str) -> Option<[f64; 3]> {
    let s = s.trim();
    let hex = s.strip_prefix('#').unwrap_or(s);
    // Chroma validates alpha but getHslColor emits only RGB-derived channels.
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let width = match hex.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let channel = |i: usize| {
        let byte = u8::from_str_radix(&hex[i * width..(i + 1) * width], 16).ok()?;
        Some(f64::from(if width == 1 { byte * 17 } else { byte }))
    };
    Some([channel(0)?, channel(1)?, channel(2)?])
}

/// chroma's hsl(), as getHslColor prints it: `H S% L%`, a grey's hue 0.
fn hsl([r, g, b]: [f64; 3]) -> String {
    let (r, g, b) = (r / 255.0, g / 255.0, b / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let (h, s) = if max == min {
        (0.0, 0.0)
    } else {
        let d = max - min;
        let s = if l < 0.5 { d / (max + min) } else { d / (2.0 - max - min) };
        let h = if max == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h * 60.0, s)
    };
    format!("{} {}% {}%", h.round(), (s * 100.0).round(), (l * 100.0).round())
}
