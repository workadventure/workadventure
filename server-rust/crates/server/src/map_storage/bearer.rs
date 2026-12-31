//! Delegated map access.
use crate::grants::{Grants, response_lifetime};
use std::time::Duration;

pub(super) async fn authorized(state: &crate::AppState, validator: &reqwest::Url, domain: &str, token: &str) -> bool {
    Grants::authorize(state.storage.grants.as_ref(), domain, token, async {
        let request = state
            .http
            .get(validator.clone())
            .query(&[("domain", domain)])
            .header("X-API-Key", token)
            .timeout(Duration::from_secs(10));
        let response = crate::admin_api::send_for_headers(request).await.map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        Ok(response_lifetime(&response))
    })
    .await
    .is_ok()
}
