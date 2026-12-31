//! Monotonic time for server deadlines and UTC timestamps for the browser.

pub use wa_core::meetings::iso_at;

pub fn iso_now() -> String {
    iso_at(crate::redis_store::now_ms())
}

pub(crate) fn monotonic_ms() -> u64 {
    static STARTED_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(STARTED_AT.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_now_is_utc_with_milliseconds() {
        assert!(iso_now().ends_with('Z') && iso_now().len() == 24);
    }
}
