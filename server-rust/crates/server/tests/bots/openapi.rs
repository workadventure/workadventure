use crate::harness::{WAIT, start, start_with};

#[tokio::test]
async fn admin_swagger_uses_the_public_admin_address() {
    use serde_json::json;
    for (url, host, schemes, base) in [
        (
            "https://admin.example.com:8443/tenant/?foo=bar#view",
            json!("admin.example.com:8443"),
            json!(["https"]),
            json!("/tenant"),
        ),
        ("//admin.example.com/", json!("admin.example.com"), json!(null), json!(null)),
        ("/admin/", json!(null), json!(null), json!("/admin")),
        ("http://admin.workadventure.localhost", json!("admin.workadventure.localhost"), json!(["http"]), json!(null)),
    ] {
        let (server, _) =
            start_with(&[("SECRET_KEY", "test"), ("ENABLE_OPENAPI_ENDPOINT", "true"), ("ADMIN_URL", url)]).await;
        let doc: serde_json::Value =
            reqwest::get(format!("{server}/openapi/admin")).await.unwrap().json().await.unwrap();
        assert_eq!(doc["host"], host);
        assert_eq!(doc["schemes"], schemes);
        assert_eq!(doc["basePath"], base);
    }
}

#[tokio::test]
async fn swagger_ui_and_its_local_assets_require_the_openapi_flag() {
    let http = reqwest::Client::builder().timeout(WAIT).redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let disabled = start().await;
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("ENABLE_OPENAPI_ENDPOINT", "true")]).await;
    for path in ["/swagger-ui", "/swagger-ui/", "/swagger-ui/swagger-ui-bundle.js", "/openapi/admin", "/openapi/pusher"]
    {
        assert_eq!(http.get(format!("{disabled}{path}")).send().await.unwrap().status(), 404);
    }
    let redirect = http.get(format!("{server}/swagger-ui")).send().await.unwrap();
    assert_eq!(redirect.status(), 308);
    assert_eq!(redirect.headers()["location"], "/swagger-ui/");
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
        if doc == "pusher" {
            let paths = &spec["paths"];
            let schemas = &spec["components"]["schemas"];
            for (method, status) in [("post", "201"), ("patch", "200"), ("delete", "204")] {
                let operation = &paths["/roomArea"][method];
                assert!(operation["responses"][status].is_object());
                assert_eq!(
                    operation["requestBody"]["content"]["application/json"]["schema"]["$ref"],
                    "#/components/schemas/MatrixRoomPropertyData"
                );
            }
            assert_eq!(schemas["MatrixRoomPropertyData"]["properties"]["shouldOpenAutomatically"]["type"], "boolean");
            for (path, schema) in [
                ("/save-name", "SaveName"),
                ("/save-textures", "SaveTextures"),
                ("/save-companion-texture", "SaveCompanionTexture"),
            ] {
                let operation = &paths[path]["post"];
                assert!(operation["responses"]["204"].is_object());
                assert_eq!(
                    operation["requestBody"]["content"]["application/json"]["schema"]["$ref"],
                    format!("#/components/schemas/{schema}")
                );
                assert!(schemas[schema]["properties"]["roomUrl"].is_object());
            }
            assert_eq!(schemas["SaveCompanionTexture"]["properties"]["texture"]["nullable"], true);
            let post = &paths["/message"]["post"];
            let schema = &post["requestBody"]["content"]["application/json"]["schema"];
            assert_eq!(schema["properties"]["targets"]["items"]["type"], "string");
            assert_eq!(schema["properties"]["type"]["enum"], serde_json::json!(["message", "capacity"]));
            assert_eq!(schema["properties"]["targets"]["items"]["minLength"], 1);
            for path in ["/message", "/room/refresh", "/external-module/event"] {
                assert!(spec["paths"][path]["post"]["responses"]["400"].is_object());
            }
            let event = &spec["paths"]["/external-module/event"]["post"];
            let data = &event["requestBody"]["content"]["application/json"]["schema"]["properties"]["data"];
            assert_eq!(data["required"], serde_json::json!(["roomId", "moduleId", "recipientUuid", "message"]));
            assert_eq!(data["properties"]["message"]["oneOf"][0]["nullable"], true);
        }
    }
    assert_eq!(http.get(format!("{base}package.json")).send().await.unwrap().status(), 404);
}
