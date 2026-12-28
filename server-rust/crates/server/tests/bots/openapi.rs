use crate::harness::{WAIT, start, start_with};

#[tokio::test]
async fn swagger_ui_and_its_local_assets_require_the_openapi_flag() {
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let disabled = start().await;
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("ENABLE_OPENAPI_ENDPOINT", "true")]).await;
    for path in ["/swagger-ui/", "/swagger-ui/swagger-ui-bundle.js", "/openapi/admin", "/openapi/pusher"] {
        assert_eq!(http.get(format!("{disabled}{path}")).send().await.unwrap().status(), 404);
    }
    let base = format!("{server}/swagger-ui/");
    let page = http.get(&base).send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
    assert!(!page.contains("https://"));
    for (asset, mime) in [
        ("swagger-ui-bundle.js", "text/javascript"),
        ("swagger-ui-standalone-preset.js", "text/javascript"),
        ("swagger-ui.css", "text/css"),
        ("index.css", "text/css"),
        ("favicon-32x32.png", "image/png"),
        ("favicon-16x16.png", "image/png"),
    ] {
        assert!(page.contains(&format!("\"./{asset}\"")));
        let response = http.get(format!("{base}{asset}")).send().await.unwrap().error_for_status().unwrap();
        assert!(response.headers()["content-type"].to_str().unwrap().starts_with(mime));
        assert!(!response.bytes().await.unwrap().is_empty());
    }
    for doc in ["admin", "pusher"] {
        let path = format!("/openapi/{doc}");
        assert!(page.contains(&path));
        let response = http.get(format!("{server}{path}")).send().await.unwrap();
        let spec: serde_json::Value = response.json().await.unwrap();
        assert!(!spec["paths"].as_object().unwrap().is_empty());
    }
    assert_eq!(http.get(format!("{base}package.json")).send().await.unwrap().status(), 404);
}
