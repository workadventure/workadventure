use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{MatchedPath, Request};
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) struct MapTransaction {
    trace_id: Uuid,
    route: String,
    start: Instant,
    timestamp: f64,
}

impl MapTransaction {
    pub(crate) fn start(request: &Request, rate: f64) -> Option<Self> {
        if rate == 0.0 {
            return None;
        }
        let trace_id = Uuid::new_v4();
        // The first 48 bits precede the UUID version and are uniformly random.
        let draw = (trace_id.as_u128() >> 80) as f64 / (1u64 << 48) as f64;
        if draw >= rate {
            return None;
        }
        let method = match request.method().as_str() {
            m @ ("GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" | "PATCH" | "DELETE") => m,
            _ => "OTHER",
        };
        // A fallback can carry the tenant, filename and query credentials.
        let path = request.extensions().get::<MatchedPath>().map_or("/{*path}", MatchedPath::as_str);
        Some(Self {
            trace_id,
            route: format!("{method} {path}"),
            start: Instant::now(),
            timestamp: SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs_f64(),
        })
    }

    pub(crate) fn finish(self, status: StatusCode) -> Value {
        let end = self.timestamp + self.start.elapsed().as_secs_f64();
        json!({
            "type": "transaction",
            "event_id": Uuid::new_v4().simple().to_string(),
            "platform": "rust",
            "transaction": self.route,
            "transaction_info": {"source":"route"},
            "start_timestamp": self.timestamp,
            "timestamp": end,
            "tags": {"service":"map-storage", "http.status_code":status.as_str()},
            "contexts": {"trace": {
                "trace_id": self.trace_id.simple().to_string(),
                "span_id": &Uuid::new_v4().simple().to_string()[..16],
                "op": "http.server"
            }},
            "spans": []
        })
    }
}
