//! Configuration, read from the environment variables of the four TypeScript services (pusher, back,
//! map-storage), with the same names and defaults. Variables that only made sense between those
//! services (API_URL, GRPC_PORT...) are accepted and ignored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use wa_core::viewer_budget::ViewerLimits;

use crate::local_admin::LocalAdminRoomMetadata;
use crate::outbox::BatchTiming;

pub(crate) const DEFAULT_FS_READS: usize = 100;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

fn parse_json_body_limit(raw: &str) -> Option<usize> {
    let value = raw.trim();
    let value = value.strip_prefix('+').unwrap_or(value);
    let split = value.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(value.len());
    let (amount, unit) = value.split_at(split);
    let exponent = match unit.trim_start().to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "kb" => 1,
        "mb" => 2,
        "gb" => 3,
        "tb" => 4,
        "pb" => 5,
        _ => return None,
    };
    let bytes = (amount.parse::<f64>().ok()? * 1024_f64.powi(exponent)).floor();
    (bytes <= MAX_SAFE_INTEGER.min(usize::MAX as u64) as f64).then_some(bytes as usize)
}

#[derive(Clone)]
pub(crate) enum WamTemplate {
    Admin(reqwest::Url),
    Collections(Vec<String>),
}

impl WamTemplate {
    fn load(env: &mut Env) -> Self {
        if let Some(url) = env.http_url("WAM_TEMPLATE_URL") {
            return Self::Admin(url);
        }
        let list = env.str("ENTITY_COLLECTION_URLS").unwrap_or_default();
        let mut collections = Vec::new();
        for (index, value) in list.split(',').map(str::trim).enumerate() {
            if !value.is_empty() {
                let name = format!("ENTITY_COLLECTION_URLS[{index}]");
                if let Some(url) = env.parse_http_url(&name, value) {
                    collections.push(url.to_string());
                }
            }
        }
        Self::Collections(collections)
    }
}

#[derive(Clone)]
pub(crate) struct AnalyticsSettings {
    pub flush_interval: Option<Duration>,
    pub timeout: Duration,
    pub max_queue: usize,
    pub max_batch: usize,
}

impl AnalyticsSettings {
    fn load(env: &mut Env) -> Self {
        let interval = env.number("ANALYTICS_FLUSH_INTERVAL_MS", 10_000);
        let timeout = env.number("ANALYTICS_TIMEOUT_MS", 2_000);
        Self {
            flush_interval: (interval > 0).then(|| Duration::from_millis(interval)),
            timeout: Duration::from_millis(if timeout == 0 { 2_000 } else { timeout }),
            max_queue: env.number("ANALYTICS_MAX_QUEUE_SIZE", 10_000),
            max_batch: env.number("ANALYTICS_MAX_BATCH_SIZE", 1_000),
        }
    }
}

#[derive(Clone)]
pub struct Config {
    // --- HTTP ---
    /// SERVER_HTTP_PORT or PUSHER_HTTP_PORT: the single HTTP/WebSocket port.
    pub http_port: u16,
    /// PROMETHEUS_PORT: a separate port for /metrics, or 0 to serve it on the main port.
    pub prometheus_port: u16,
    pub prometheus_token: Option<String>,
    pub room_api_port: u16,
    /// Maximum encoded protobuf payload per Room API message, in either direction.
    pub grpc_max_message_size: usize,
    /// ROOM_API_BIND_HOST (legacy GRPC_BIND_HOST): bind host for the Room API gRPC server (default `[::]`, dual-stack).
    pub grpc_bind_host: String,
    pub(crate) moderation: Option<crate::moderation_peers::Settings>,
    pub drain_timeout_ms: u64,
    pub(crate) analytics: AnalyticsSettings,
    pub allowed_cors_origin: String,
    pub enable_openapi_endpoint: bool,
    pub admin_url: Option<String>,
    pub admin_api_url: Option<String>,
    pub autologin_url: Option<String>,

    // --- Security ---
    pub secret_key: String,
    pub disable_anonymous: bool,

    // --- WebSocket ---
    pub socket_idle_timer: Duration,
    pub client_disconnection_retention: Duration,
    pub batch: BatchTiming,
    pub viewer_budget: Option<ViewerLimits>,
    /// SERVER_OUTBOX_BUDGET_MB: what all the outbound queues may hold together (new, default 256).
    pub outbox_budget: usize,
    /// Concurrent room sessions, including those retained for reconnection.
    pub max_connections: Option<usize>,
    /// SERVER_RESUME_BUDGET_MB: what all the resume buffers may hold together (new, default 256).
    pub resume_budget: usize,
    pub resume_store_max_messages: Option<usize>,
    pub admin_ws_max_backpressure_bytes: usize,
    pub resume_store_max_bytes: Option<usize>,

    // --- Proximity (back) ---
    pub minimum_distance: f64,
    pub group_radius: f64,
    pub max_per_group: usize,
    pub cpu_overheat_threshold: u32,

    // --- map-storage ---
    /// SERVER_MAP_STORAGE_PORT: the socle sends the map-storage host there.
    pub map_storage_port: u16,
    /// PATH_PREFIX: where map-storage is mounted (`/map-storage` in single-domain).
    pub map_storage_prefix: String,
    pub public_map_storage_url: Option<reqwest::Url>,
    pub(crate) wam_template: WamTemplate,
    pub map_auth: MapAuth,
    /// USE_DOMAIN_NAME_IN_PATH: each tenant's maps under the folder of its domain (SaaS).
    pub use_domain_name_in_path: bool,
    /// PUSHER_WS_PORT: the WebSocket port of the pusher, which the chart routes `/ws/` to; 0 or the HTTP port
    /// to serve WebSockets on the HTTP port only.
    pub ws_port: u16,
    /// STORAGE_DIRECTORY: where the maps live.
    pub storage_directory: String,
    pub max_simultaneous_fs_reads: usize,
    pub(crate) s3_max_parallel_requests: usize,
    pub(crate) s3_upload_concurrency_limit: usize,
    pub max_uncompressed_size: usize,
    pub(crate) json_body_limit: usize,

    // --- Variables (back) ---
    pub player_variables_max_ttl: Option<Duration>,
    pub redis_host: Option<String>,
    pub redis_port: u16,
    pub redis_password: Option<String>,
    /// STORE_VARIABLES_FOR_LOCAL_MAPS: check and save the variables of maps on a private network too.
    pub store_variables_for_local_maps: bool,

    // --- Front ---
    pub front_url: String,
    pub pusher_url: String,
    pub recording_webhook_url: Option<reqwest::Url>,
    pub assets_url: Option<String>,
    pub assets_internal_url: Option<String>,
    pub front_assets_directory: Option<PathBuf>,
    pub start_room_url: String,
    /// BYPASS_APP, or BYPASS_PWA when BYPASS_APP is unset, or false.
    pub bypass_app: bool,
    /// ONBOARDING_START_DELAY: seconds (digits only), 30 by default.
    pub onboarding_start_delay: u64,
    /// ONBOARDING_URL: an absolute URL or a path.
    pub onboarding_url: Option<String>,
    pub local_admin_room_metadata: LocalAdminRoomMetadata,
    pub posthog_replay_enabled: bool,
    pub posthog_replay_sample_rate: f64,

    /// Every variable, for the parts that pass values through untouched (the front configuration).
    pub raw: HashMap<String, String>,
}

// The raw environment also contains credentials for services outside map storage.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("http_port", &self.http_port)
            .field("map_storage_port", &self.map_storage_port)
            .field("map_auth", &self.map_auth)
            .finish_non_exhaustive()
    }
}

pub struct Env {
    vars: HashMap<String, String>,
    errors: Vec<String>,
}

impl Env {
    pub fn from_process() -> Self {
        Self::new(std::env::vars().collect())
    }

    pub fn new(vars: HashMap<String, String>) -> Self {
        Self { vars, errors: Vec::new() }
    }

    /// Like zod's `emptyStringToUndefined`: an empty variable counts as unset.
    pub fn str(&self, name: &str) -> Option<String> {
        self.vars.get(name).filter(|v| !v.is_empty()).cloned()
    }

    fn http_url(&mut self, name: &str) -> Option<reqwest::Url> {
        let value = self.str(name)?;
        self.parse_http_url(name, &value)
    }

    fn parse_http_url(&mut self, name: &str, value: &str) -> Option<reqwest::Url> {
        match reqwest::Url::parse(value) {
            Ok(url) if matches!(url.scheme(), "http" | "https") && url.has_host() => Some(url),
            _ => {
                self.errors.push(format!("{name}: expected an HTTP or HTTPS URL"));
                None
            }
        }
    }

    fn public_url(&mut self, name: &str, value: Option<String>) -> Option<reqwest::Url> {
        let mut url = self.parse_http_url(name, &value?)?;
        if !url.username().is_empty() || url.password().is_some() {
            self.errors.push(format!("{name}: credentials are not allowed in a public URL"));
            return None;
        }
        url.set_query(None);
        url.set_fragment(None);
        Some(url)
    }

    fn cors_origin(&mut self) -> String {
        let name = "ALLOWED_CORS_ORIGIN";
        let Some(value) = self.vars.get(name) else { return String::new() };
        if value == "*" {
            return value.clone();
        }
        if let Ok(url) = reqwest::Url::parse(value)
            && matches!(url.scheme(), "http" | "https")
            && url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
        {
            return url.origin().ascii_serialization();
        }
        self.errors.push(format!("{name}: expected * or an HTTP or HTTPS origin"));
        String::new()
    }

    fn admin_api_base(&mut self, pusher: &str) -> Option<String> {
        let name = "ADMIN_API_URL";
        let value = self.str(name)?;
        let url = if value.starts_with('/') {
            let base = self.parse_http_url("PUSHER_URL", pusher)?;
            let Some(url) = base.join(&value).ok().filter(|url| url.origin() == base.origin()) else {
                self.errors.push(format!("{name}: expected a path on the PUSHER_URL origin"));
                return None;
            };
            url
        } else {
            self.parse_http_url(name, &value)?
        };
        self.service_base(name, url)
    }

    fn asset_base(&mut self, name: &str) -> Option<String> {
        let url = self.http_url(name)?;
        self.service_base(name, url)
    }

    fn service_base(&mut self, name: &str, url: reqwest::Url) -> Option<String> {
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            self.errors.push(format!("{name}: expected a base URL without credentials, query or fragment"));
            return None;
        }
        Some(url.as_str().trim_end_matches('/').to_owned())
    }

    pub fn required(&mut self, name: &str) -> String {
        self.str(name).unwrap_or_else(|| {
            self.errors.push(format!("{name}: required"));
            String::new()
        })
    }

    /// PositiveIntAsString accepts ASCII digits, including zero. An empty value uses the default.
    pub fn number<T: std::str::FromStr>(&mut self, name: &str, default: T) -> T {
        let Some(value) = self.str(name) else { return default };
        if value.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = value.parse()
        {
            return n;
        }
        self.errors.push(format!("{name}: expected an integer in range using ASCII digits"));
        default
    }

    fn json_body_limit(&mut self) -> usize {
        let name = "BODY_PARSER_JSON_SIZE_LIMIT";
        let Some(raw) = self.str(name) else { return 100 * 1024 * 1024 };
        parse_json_body_limit(&raw).unwrap_or_else(|| {
            self.errors.push(format!(
                "{name}: expected a nonnegative size in bytes, KB, MB, GB, TB or PB within the safe integer range"
            ));
            0
        })
    }

    fn concurrency_limit(&mut self, name: &str, default: usize) -> usize {
        // The TypeScript service reads the same limits as JavaScript numbers.
        let max = MAX_SAFE_INTEGER.min(tokio::sync::Semaphore::MAX_PERMITS as u64);
        let limit = self.number(name, default);
        if !(1..=max).contains(&(limit as u64)) {
            self.errors.push(format!("{name}: expected a concurrency limit between 1 and {max}"));
        }
        limit
    }

    fn budget_bytes(&mut self, name: &str) -> usize {
        self.number::<usize>(name, 256).checked_mul(1024 * 1024).unwrap_or_else(|| {
            self.errors.push(format!("{name}: memory budget exceeds the supported byte range"));
            0
        })
    }

    pub fn saturating_digits(&mut self, name: &str, default: u64) -> u64 {
        match self.str(name) {
            None => default,
            Some(v) if v.bytes().all(|byte| byte.is_ascii_digit()) => v.parse::<u64>().unwrap_or(u64::MAX),
            Some(_) => {
                self.errors.push(format!("{name}: expected ASCII digits"));
                default
            }
        }
    }

    /// `BoolAsString.optional()` that stays unset when absent: "" counts as set, and false (toBool).
    pub fn optional_bool(&mut self, name: &str) -> Option<bool> {
        match self.vars.get(name)?.as_str() {
            "true" | "1" => Some(true),
            "false" | "0" | "" => Some(false),
            v => {
                self.errors.push(format!("{name}: expected true or false, got {v:?}"));
                None
            }
        }
    }

    /// Like `AbsoluteOrRelativeUrl`: an absolute URL (WHATWG) or a path starting with `/`.
    pub fn url_or_path(&mut self, name: &str) -> Option<String> {
        let v = self.str(name)?;
        if v.starts_with('/') || reqwest::Url::parse(&v).is_ok() {
            return Some(v);
        }
        self.errors.push(format!("{name}: expected a URL or a path starting with /"));
        None
    }

    /// Like `BoolAsString`: "true"/"1" and "false"/"0".
    pub fn bool(&mut self, name: &str, default: bool) -> bool {
        match self.str(name).as_deref() {
            None => default,
            Some("true" | "1") => true,
            Some("false" | "0") => false,
            Some(v) => {
                self.errors.push(format!("{name}: expected true or false, got {v:?}"));
                default
            }
        }
    }
}

// Resolve hostnames only when the Room API actually starts listening.
fn normalize_bind_host(host: &str) -> Option<String> {
    if let Some(literal) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return literal.parse::<std::net::Ipv6Addr>().ok().map(|ip| ip.to_string());
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Some(ip.to_string());
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    let valid = name.len() <= 253
        && name.bytes().any(|b| b.is_ascii_alphabetic())
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    valid.then(|| host.to_owned())
}

// Match the back's Zod email validator for the optional installation contact.
fn security_email(value: &str) -> bool {
    let Some((local, host)) = value.split_once('@') else { return false };
    let Some((domain, suffix)) = host.rsplit_once('.') else { return false };
    !local.is_empty()
        && !local.starts_with('.')
        && !local.ends_with(['.', '\''])
        && !local.contains("..")
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"_'+-.".contains(&b))
        && domain.split('.').all(|label| {
            label.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && suffix.len() >= 2
        && suffix.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Validate settings consumed from Config::raw without changing which keys are present.
/// The browser, local Admin and storage adapters apply their own defaults.
fn validate_forwarded_settings(env: &mut Env) {
    if env.vars.get("SECURITY_EMAIL").is_some_and(|value| !security_email(value)) {
        env.errors.push("SECURITY_EMAIL: expected an email address".into());
    }
    for name in ["ICON_URL", "CONTACT_URL"] {
        env.url_or_path(name);
    }
    for name in [
        "CARDS_ENABLED",
        "DEBUG_MODE",
        "DEFAULT_CAMERA_PRIVACY_SETTINGS",
        "DEFAULT_MICROPHONE_PRIVACY_SETTINGS",
        "ENABLE_CHAT",
        "ENABLE_CHAT_DISCONNECTED_LIST",
        "ENABLE_CHAT_ONLINE_LIST",
        "ENABLE_CHAT_UPLOAD",
        "ENABLE_ISSUE_REPORT",
        "ENABLE_MAP_EDITOR",
        "ENABLE_REPORT_ISSUES_MENU",
        "ENABLE_SAY",
        "ENABLE_TELEMETRY",
        "ENABLE_TUTORIAL",
        "ENABLE_WEB_HOOK",
        "ERASER_ENABLED",
        "EXCALIDRAW_ENABLED",
        "GOOGLE_DOCS_ENABLED",
        "GOOGLE_DRIVE_ENABLED",
        "GOOGLE_SHEETS_ENABLED",
        "GOOGLE_SLIDES_ENABLED",
        "JITSI_PRIVATE_MODE",
        "KLAXOON_ENABLED",
        "LIVEKIT_SWITCH_ON_CPU_LIMITATION",
        "MAP_EDITOR_ALLOW_ALL_USERS",
        "OPENID_RP_INITIATED_LOGOUT",
        "SKIP_CAMERA_PAGE",
        "SKIP_RENDER_OPTIMIZATIONS",
        "TLDRAW_ENABLED",
        "YOUTUBE_ENABLED",
    ] {
        env.optional_bool(name);
    }
    for name in [
        "MAX_DISPLAYED_VIDEOS",
        "MAX_USERNAME_LENGTH",
        "MAX_USERS_FOR_WEBRTC",
        "PROXIMITY_FILE_TRANSFER_MAX_USERS",
        "S3_CONNECTION_TIMEOUT",
        "S3_REQUEST_TIMEOUT",
        "TURN_CREDENTIALS_RENEWAL_TIME",
        "WOKA_SPEED",
    ] {
        env.number::<u64>(name, 0);
    }
    if let Some(value) = env.str("LIVEKIT_PIXEL_DENSITY") {
        let (whole, fraction) = value.split_once('.').unwrap_or(("", &value));
        if fraction.is_empty()
            || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit())
            || !value.parse::<f64>().is_ok_and(f64::is_finite)
        {
            env.errors.push("LIVEKIT_PIXEL_DENSITY: expected a nonnegative decimal".into());
        }
    }
    let name_policies = &["user_input", "allow_override_opid", "force_opid"][..];
    for (name, allowed) in [
        ("PROVIDE_DEFAULT_WOKA_NAME", &["no", "random", "fix", "fix-plus-random-numbers"][..]),
        ("PROVIDE_DEFAULT_WOKA_TEXTURE", &["no", "random", "fix"][..]),
        ("OPENID_WOKA_NAME_POLICY", name_policies),
        ("OPID_WOKA_NAME_POLICY", name_policies),
    ] {
        if env.str(name).is_some_and(|value| !allowed.contains(&value.as_str())) {
            env.errors.push(format!("{name}: expected one of {}", allowed.join(", ")));
        }
    }
}

/// DesktopVersionPolicy compares decimal components by length then digits, without a machine integer limit.
fn desktop_release(value: &str) -> Option<[(usize, &str); 3]> {
    let mut parts = value.split('.');
    let release = [parts.next()?, parts.next()?, parts.next()?];
    if parts.next().is_some()
        || release.iter().any(|part| {
            part.is_empty() || (part.len() > 1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return None;
    }
    Some(release.map(|part| (part.len(), part)))
}

fn validate_desktop_policy(env: &mut Env) {
    let recommended = env.str("DESKTOP_APP_RECOMMENDED_VERSION");
    let minimum = env.str("DESKTOP_APP_MINIMUM_VERSION");
    let [recommended_release, minimum_release] = [
        ("DESKTOP_APP_RECOMMENDED_VERSION", recommended.as_deref()),
        ("DESKTOP_APP_MINIMUM_VERSION", minimum.as_deref()),
    ]
    .map(|(name, value)| {
        let release = desktop_release(value?);
        if release.is_none() {
            env.errors.push(format!("{name}: use an exact stable version, e.g. 1.2.3"));
        }
        release
    });
    if let (Some(recommended), Some(minimum)) = (recommended_release, minimum_release)
        && recommended < minimum
    {
        env.errors.push("DESKTOP_APP_RECOMMENDED_VERSION: must be at least the minimum supported version".into());
    }
    if let Some(value) = env.str("DESKTOP_APP_DOWNLOAD_URL") {
        if !reqwest::Url::parse(&value)
            .is_ok_and(|url| url.scheme() == "https" && url.username().is_empty() && url.password().is_none())
        {
            env.errors.push("DESKTOP_APP_DOWNLOAD_URL: use an HTTPS download URL without credentials".into());
        }
    } else if recommended.is_some() || minimum.is_some() {
        env.errors.push("DESKTOP_APP_DOWNLOAD_URL: required when pinning a desktop version".into());
    }
}

fn optional_limit(env: &mut Env, name: &str) -> Option<usize> {
    let value = env.saturating_digits(name, 0);
    (value > 0).then(|| usize::try_from(value).unwrap_or(usize::MAX))
}

pub(crate) fn js_number(value: &str) -> f64 {
    let value = value.trim();
    if value.is_empty() {
        return 0.0;
    }
    let radix_value = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map(|digits| (16, digits))
        .or_else(|| value.strip_prefix("0b").or_else(|| value.strip_prefix("0B")).map(|digits| (2, digits)))
        .or_else(|| value.strip_prefix("0o").or_else(|| value.strip_prefix("0O")).map(|digits| (8, digits)));
    if let Some((radix, digits)) = radix_value {
        return u64::from_str_radix(digits, radix).map_or(f64::NAN, |number| number as f64);
    }
    value.parse::<f64>().unwrap_or(f64::NAN)
}

/// Keep browser and map-storage sampling in sync. An invalid rate disables traces.
pub(crate) fn sentry_traces_sample_rate(raw: &HashMap<String, String>) -> f64 {
    let Some(value) = raw.get("SENTRY_TRACES_SAMPLE_RATE").filter(|value| !value.is_empty()) else {
        return 0.1;
    };
    let rate = js_number(value);
    if (0.0..=1.0).contains(&rate) { rate } else { 0.0 }
}

#[derive(Clone)]
pub struct MapAuth {
    pub(crate) basic: Option<Vec<u8>>,
    pub(crate) digest: Option<(String, String)>,
    pub(crate) bearer: Option<BearerAuth>,
}

#[derive(Clone)]
pub(crate) struct BearerAuth {
    pub token: Option<String>,
    pub validator: Option<reqwest::Url>,
}

impl std::fmt::Debug for MapAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapAuth")
            .field("basic", &self.basic.is_some())
            .field("digest", &self.digest.is_some())
            .field("bearer", &self.bearer.is_some())
            .finish()
    }
}

impl MapAuth {
    fn load(env: &mut Env) -> Self {
        let strategy = env.str("AUTHENTICATION_STRATEGY");
        let legacy = strategy.as_deref();
        if !matches!(legacy, None | Some("Basic" | "Bearer" | "Digest")) {
            env.errors.push("AUTHENTICATION_STRATEGY: expected Basic, Bearer or Digest".into());
        }
        let basic = env.bool("ENABLE_BASIC_AUTHENTICATION", false) || legacy == Some("Basic");
        let digest = env.bool("ENABLE_DIGEST_AUTHENTICATION", false) || legacy == Some("Digest");
        let bearer = env.bool("ENABLE_BEARER_AUTHENTICATION", false) || legacy == Some("Bearer");
        let (basic, digest) = if basic || digest {
            let user = env.required("AUTHENTICATION_USER");
            let password = env.required("AUTHENTICATION_PASSWORD");
            (basic.then(|| format!("{user}:{password}").into_bytes()), digest.then_some((user, password)))
        } else {
            (None, None)
        };
        let token = env.str("AUTHENTICATION_TOKEN");
        if bearer && token.is_none() && env.str("AUTHENTICATION_VALIDATOR_URL").is_none() {
            env.errors.push("Bearer requires AUTHENTICATION_TOKEN or AUTHENTICATION_VALIDATOR_URL".into());
        }
        let validator = env.http_url("AUTHENTICATION_VALIDATOR_URL");
        let bearer = bearer.then_some(BearerAuth { token, validator });
        Self { basic, bearer, digest }
    }
}

/// Map storage creates missing directories on upload. Resolve existing ancestors before
/// comparing the paths so a symlink or a missing child cannot hide overlapping roots.
fn storage_path(storage: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(storage)?;
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(parent) => {
                let suffix = path.strip_prefix(ancestor).expect("ancestor");
                if suffix.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
                    return Err(std::io::Error::other("ambiguous storage path"));
                }
                return Ok(parent.join(suffix));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::other("cannot resolve storage path"))
}

impl Config {
    pub(crate) fn woka_name_policy(&self) -> &str {
        ["OPENID_WOKA_NAME_POLICY", "OPID_WOKA_NAME_POLICY"]
            .into_iter()
            .filter_map(|key| self.raw.get(key))
            .find(|value| !value.is_empty())
            .map_or("user_input", String::as_str)
    }

    fn local_front(&self) -> std::io::Result<Option<PathBuf>> {
        if self.assets_url.is_some() {
            return Ok(None);
        }
        let root = match self.raw.get("FRONT_ASSETS_DIRECTORY").filter(|s| !s.is_empty()) {
            Some(path) => Path::new(path),
            None if Path::new("dist/public/index.html").is_file() => Path::new("dist/public"),
            None => return Ok(None),
        }
        .canonicalize()?;
        let index = root.join("index.html");
        if !index.is_file() || index.canonicalize()? != index {
            return Err(std::io::Error::other("expected a regular index.html"));
        }
        let maps = storage_path(self.storage_directory.as_ref())?;
        if maps.starts_with(&root) || root.starts_with(&maps) {
            return Err(std::io::Error::other("frontend and writable map directories overlap"));
        }
        Ok(Some(root))
    }

    pub fn public_map_storage_base(&self) -> &str {
        self.public_map_storage_url.as_ref().map_or("", |url| url.as_str().trim_end_matches('/'))
    }

    pub fn load(mut env: Env) -> Result<Self, Vec<String>> {
        let mut recording_webhook_url = env.public_url("PLAY_URL", env.vars.get("PLAY_URL").cloned());
        if let Some(url) = &mut recording_webhook_url {
            url.set_path("/livekit/egress/webhook");
        }
        let public_map_storage_url = env.public_url("PUBLIC_MAP_STORAGE_URL", env.str("PUBLIC_MAP_STORAGE_URL"));
        env.http_url("DIRECT_UPLOAD_URL");
        env.http_url("AWS_URL");
        env.http_url("BBB_URL");
        env.http_url("POSTHOG_URL");
        if let Some(value) = env.str("REPORT_ISSUES_URL")
            && !reqwest::Url::parse(&value).is_ok_and(|url| matches!(url.scheme(), "http" | "https" | "mailto"))
        {
            env.errors.push("REPORT_ISSUES_URL: expected an HTTP, HTTPS or mailto URL".into());
        }
        env.http_url("LIVEKIT_RECORDING_S3_ENDPOINT");
        env.http_url("LIVEKIT_RECORDING_S3_CDN_ENDPOINT");
        validate_desktop_policy(&mut env);
        validate_forwarded_settings(&mut env);
        // SERVER_HTTP_PORT is the socle's name for it (dev/stack.yaml).
        let http_port = match env.str("SERVER_HTTP_PORT") {
            Some(_) => env.number("SERVER_HTTP_PORT", 3000),
            None => env.number("PUSHER_HTTP_PORT", 3000),
        };
        let prometheus_port = env.number("PROMETHEUS_PORT", 0);
        let openid = env.str("OPENID_CLIENT_ID").is_some() || env.str("OPID_CLIENT_ID").is_some();
        if openid && env.str("PUSHER_URL").is_none() {
            env.errors.push("PUSHER_URL: required".into());
        }
        let pusher_url = env.url_or_path("PUSHER_URL").unwrap_or_default();
        let admin_api_url = env.admin_api_base(&pusher_url);
        let assets_url = env.asset_base("ASSETS_URL");
        let (bypass_app, bypass_pwa) = (env.optional_bool("BYPASS_APP"), env.optional_bool("BYPASS_PWA"));
        let viewer_budget_enabled = env.bool("PUSHER_VIEWER_BUDGET_ENABLED", false);
        let full_rate_peers = env.saturating_digits("PUSHER_VIEWER_FULL_RATE_PEERS", 150);
        let max_peers = env.saturating_digits("PUSHER_VIEWER_MAX_PEERS", 400);
        let viewer_budget = viewer_budget_enabled.then(|| ViewerLimits::new(full_rate_peers, max_peers));
        let posthog_replay_enabled = env.bool("POSTHOG_REPLAY_ENABLED", false);
        let posthog_replay_sample_rate = env
            .str("POSTHOG_REPLAY_SAMPLE_RATE")
            .map(|value| js_number(&value))
            .filter(|rate| rate.is_finite() && (0.0..=1.0).contains(rate))
            .unwrap_or(0.1);
        let batch = BatchTiming::new(
            env.saturating_digits("PUSHER_BATCH_INTERVAL_MS", 100),
            env.saturating_digits("PUSHER_BATCH_EARLY_FLUSH_MS", 0),
        );
        let resume_store_max_messages = optional_limit(&mut env, "PUSHER_RESUME_STORE_MAX_MESSAGES");
        let resume_store_max_bytes = optional_limit(&mut env, "PUSHER_RESUME_STORE_MAX_BYTES");
        let local_admin_room_metadata = match env.str("LOCAL_ADMIN_ROOM_METADATA") {
            Some(raw) => match LocalAdminRoomMetadata::parse(&raw) {
                Ok(metadata) => metadata,
                Err(error) => {
                    env.errors.push(error);
                    LocalAdminRoomMetadata::default()
                }
            },
            None => LocalAdminRoomMetadata::default(),
        };
        let bind_key = if env.str("ROOM_API_BIND_HOST").is_some() { "ROOM_API_BIND_HOST" } else { "GRPC_BIND_HOST" };
        let grpc_bind_host = match env.str(bind_key) {
            None => "::".to_owned(),
            Some(raw) => normalize_bind_host(raw.trim()).unwrap_or_else(|| {
                env.errors.push(format!("{bind_key}: expected an IP address or hostname"));
                "::".to_owned()
            }),
        };
        let admin_url = env.url_or_path("ADMIN_URL");
        let autologin_url = match env.vars.get("AUTOLOGIN_URL") {
            None => admin_url.as_ref().map(|base| format!("{}/workadventure/login", base.trim_end_matches('/'))),
            Some(url) if url.starts_with('/') => Some(url.clone()),
            Some(_) => env.http_url("AUTOLOGIN_URL").map(String::from),
        };
        let mut config = Config {
            front_assets_directory: None,
            http_port,
            prometheus_port: if prometheus_port == http_port { 0 } else { prometheus_port },
            prometheus_token: env.str("PROMETHEUS_AUTHORIZATION_TOKEN"),
            room_api_port: env.number("ROOM_API_PORT", 50051),
            grpc_max_message_size: env.number("GRPC_MAX_MESSAGE_SIZE", 20 * 1024 * 1024),
            grpc_bind_host,
            moderation: crate::moderation_peers::Settings::load(&env).unwrap_or_else(|error| {
                env.errors.push(error.into());
                None
            }),
            analytics: AnalyticsSettings::load(&mut env),
            drain_timeout_ms: env.number("DRAIN_TIMEOUT_MS", 20_000),
            allowed_cors_origin: env.cors_origin(),
            enable_openapi_endpoint: env.bool("ENABLE_OPENAPI_ENDPOINT", false),
            admin_url,
            admin_api_url,
            autologin_url,
            secret_key: env.required("SECRET_KEY"),
            disable_anonymous: env.bool("DISABLE_ANONYMOUS", false),
            socket_idle_timer: Duration::from_secs(env.number("SOCKET_IDLE_TIMER", 120)),
            client_disconnection_retention: Duration::from_millis(
                env.number("CLIENT_DISCONNECTION_RETENTION_MS", 30_000),
            ),
            batch,
            viewer_budget,
            max_connections: optional_limit(&mut env, "SERVER_MAX_CONNECTIONS")
                .or_else(|| optional_limit(&mut env, "MAX_CONNECTIONS")),
            outbox_budget: env.budget_bytes("SERVER_OUTBOX_BUDGET_MB"),
            resume_budget: env.budget_bytes("SERVER_RESUME_BUDGET_MB"),
            resume_store_max_messages,
            admin_ws_max_backpressure_bytes: env
                .saturating_digits("PUSHER_ADMIN_WS_MAX_BACKPRESSURE_BYTES", 1024 * 1024)
                .min(tokio::sync::Semaphore::MAX_PERMITS as u64) as usize,
            resume_store_max_bytes,
            minimum_distance: env.number::<u64>("MINIMUM_DISTANCE", 64) as f64,
            group_radius: env.number::<u64>("GROUP_RADIUS", 48) as f64,
            max_per_group: env.number("MAX_PER_GROUP", 4),
            cpu_overheat_threshold: env.number("CPU_OVERHEAT_THRESHOLD", 80),
            map_storage_port: env.number("SERVER_MAP_STORAGE_PORT", 3002),
            map_auth: MapAuth::load(&mut env),
            public_map_storage_url,
            wam_template: WamTemplate::load(&mut env),
            map_storage_prefix: env.str("PATH_PREFIX").map(|p| p.trim_end_matches('/').to_owned()).unwrap_or_default(),
            use_domain_name_in_path: env.bool("USE_DOMAIN_NAME_IN_PATH", false),
            ws_port: env.number("PUSHER_WS_PORT", 3001),
            json_body_limit: env.json_body_limit(),
            max_uncompressed_size: env
                .saturating_digits("MAX_UNCOMPRESSED_SIZE", 1024 * 1024 * 1024)
                .try_into()
                .unwrap_or(usize::MAX),
            max_simultaneous_fs_reads: env.concurrency_limit("MAX_SIMULTANEOUS_FS_READS", DEFAULT_FS_READS),
            s3_max_parallel_requests: env.concurrency_limit("S3_MAX_PARALLEL_REQUESTS", 50),
            s3_upload_concurrency_limit: env.concurrency_limit("S3_UPLOAD_CONCURRENCY_LIMIT", 100),
            storage_directory: env.str("STORAGE_DIRECTORY").unwrap_or_else(|| "./public".into()),
            player_variables_max_ttl: env
                .str("PLAYER_VARIABLES_MAX_TTL")
                .map(|s| js_number(&s))
                .filter(|seconds| *seconds >= 0.0)
                .map(|seconds| Duration::from_millis((seconds * 1000.0) as u64)),
            redis_host: env.str("REDIS_HOST"),
            redis_port: env.number("REDIS_PORT", 6379),
            redis_password: env.str("REDIS_PASSWORD"),
            store_variables_for_local_maps: env.bool("STORE_VARIABLES_FOR_LOCAL_MAPS", false),
            front_url: env.url_or_path("FRONT_URL").unwrap_or_default(),
            assets_internal_url: env.asset_base("ASSETS_INTERNAL_URL").or_else(|| assets_url.clone()),
            assets_url,
            pusher_url,
            recording_webhook_url,
            start_room_url: env
                .str("START_ROOM_URL")
                .unwrap_or_else(|| "/_/global/maps.workadventu.re/starter/map.json".to_owned()),
            bypass_app: bypass_app.or(bypass_pwa).unwrap_or(false),
            onboarding_start_delay: env.saturating_digits("ONBOARDING_START_DELAY", 30),
            onboarding_url: env.url_or_path("ONBOARDING_URL"),
            local_admin_room_metadata,
            posthog_replay_enabled,
            posthog_replay_sample_rate,
            raw: env.vars.clone(),
        };
        match config.local_front() {
            Ok(Some(root)) => {
                config.front_assets_directory = Some(root);
                config.assets_internal_url = None;
            }
            Ok(None) => {}
            Err(error) => env.errors.push(format!("FRONT_ASSETS_DIRECTORY: {error}")),
        }
        if env.errors.is_empty() { Ok(config) } else { Err(env.errors) }
    }
}

#[cfg(test)]
mod tests {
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
}
