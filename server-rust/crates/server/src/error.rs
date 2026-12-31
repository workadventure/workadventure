use axum::response::{IntoResponse, Response};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct ErrorReport {
    id: Uuid,
    pub kind: String,
    pub message: String,
    pub entry_point: String,
}

impl ErrorReport {
    pub fn new(kind: impl Into<String>, message: impl Into<String>, entry_point: impl Into<String>) -> Self {
        Self { id: Uuid::new_v4(), kind: kind.into(), message: message.into(), entry_point: entry_point.into() }
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn panic(info: &std::panic::PanicHookInfo<'_>) -> Self {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        let message = match info.location() {
            Some(location) => format!("{message} at {}:{}", location.file(), location.line()),
            None => message.to_owned(),
        };
        Self::new("panic", message, "pusher.error")
    }
}

pub struct ApiError {
    response: Response,
    report: ErrorReport,
}

impl ApiError {
    pub fn new(response: Response, report: ErrorReport) -> Self {
        Self { response, report }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = self.response;
        response.extensions_mut().insert(self.report);
        response
    }
}
