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
mod tests;
