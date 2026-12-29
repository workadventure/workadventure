//! Keep tracing capture in its own test process so concurrent servers cannot affect it.
use std::sync::Arc;

use wa_server::AppState;
use wa_server::config::{Config, Env};

#[derive(Clone, Default)]
struct Logs(Arc<parking_lot::Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_server_without_a_front_source_reports_it_at_startup() {
    let logs = Logs::default();
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || sink.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let vars = [("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect();
    wa_server::front::poll_template(AppState::new(Config::load(Env::new(vars)).unwrap())).await;

    let logs = String::from_utf8(logs.0.lock().clone()).unwrap();
    assert!(logs.contains("ERROR") && logs.contains("ASSETS_INTERNAL_URL"), "logs: {logs:?}");
}
