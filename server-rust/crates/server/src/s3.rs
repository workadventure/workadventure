//! The recordings bucket (LIVEKIT_RECORDING_S3_*), with `aws-sdk-s3`: path-style requests on the configured
//! endpoint, ListObjects v1 as the pusher, presigned GET URLs on LIVEKIT_RECORDING_S3_CDN_ENDPOINT when set.

use std::time::Duration;

use aws_config::default_provider::credentials::DefaultCredentialsChain;
use aws_credential_types::provider::ProvideCredentials;
use aws_sdk_s3::Client;
use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use aws_sdk_s3::operation::put_object::builders::PutObjectFluentBuilder;
use aws_sdk_s3::presigning::PresigningConfig;

use crate::config::Config;

#[derive(Clone, Debug)]
pub struct Bucket {
    client: Client,
    /// Signs the URLs given to browsers: the public (CDN) endpoint, or the same one.
    public: Client,
    bucket: String,
}

/// An object of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub key: String,
    pub size: Option<u64>,
}

fn setting<'a>(config: &'a Config, key: &str) -> Option<&'a str> {
    config.raw.get(&format!("LIVEKIT_RECORDING_S3_{key}")).map(String::as_str).filter(|v| !v.is_empty())
}

pub(crate) fn recording_region(config: &Config) -> &str {
    setting(config, "REGION").unwrap_or("us-east-1")
}

fn s3_client(endpoint: Option<&str>, region: &str, credentials: impl ProvideCredentials + 'static) -> Client {
    let mut config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new(region.to_owned()))
        .force_path_style(true)
        .credentials_provider(credentials);
    if let Some(endpoint) = endpoint {
        config = config.endpoint_url(endpoint.trim_end_matches('/'));
    }
    Client::from_conf(config.build())
}

impl Bucket {
    /// None unless the five variables are set (the pusher answers empty lists then).
    pub fn from_config(config: &Config) -> Option<Self> {
        Self::configured(config, Some(setting(config, "ENDPOINT")?), setting(config, "REGION")?)
    }

    /// Downloads may be signed against just the public endpoint. Listing and
    /// deleting still require the storage endpoint.
    pub(super) fn for_download(config: &Config) -> Option<Self> {
        let endpoint = setting(config, "CDN_ENDPOINT").or_else(|| setting(config, "ENDPOINT"))?;
        Self::configured(config, Some(endpoint), setting(config, "REGION")?)
    }

    /// LiveKit resolves its own credentials. Only the server's manifest writer uses the AWS chain.
    pub(crate) async fn for_manifest(config: &Config) -> Option<Self> {
        let bucket = setting(config, "BUCKET")?.to_owned();
        let region = recording_region(config);
        let endpoint = setting(config, "ENDPOINT");
        if setting(config, "ACCESS_KEY").is_some() || setting(config, "SECRET_KEY").is_some() {
            return Self::configured(config, endpoint, region);
        }
        let credentials = DefaultCredentialsChain::builder().region(Region::new(region.to_owned())).build().await;
        let client = s3_client(endpoint, region, credentials);
        Some(Self { public: client.clone(), client, bucket })
    }

    fn configured(config: &Config, endpoint: Option<&str>, region: &str) -> Option<Self> {
        let bucket = setting(config, "BUCKET")?.to_owned();
        let credentials = Credentials::new(
            setting(config, "ACCESS_KEY")?,
            setting(config, "SECRET_KEY")?,
            None,
            None,
            "LIVEKIT_RECORDING_S3",
        );
        let client = s3_client(endpoint, region, credentials.clone());
        let public = match setting(config, "CDN_ENDPOINT") {
            Some(cdn) if Some(cdn) != endpoint => s3_client(Some(cdn), region, credentials),
            _ => client.clone(),
        };
        Some(Self { client, public, bucket })
    }

    fn manifest_request(&self, key: &str, manifest: &serde_json::Value) -> Result<PutObjectFluentBuilder, String> {
        let body = serde_json::to_vec_pretty(manifest).map_err(|e| e.to_string())?;
        Ok(self.client.put_object().bucket(&self.bucket).key(key).content_type("application/json").body(body.into()))
    }

    pub async fn write_manifest(&self, key: &str, manifest: &serde_json::Value) -> Result<(), String> {
        self.manifest_request(key, manifest)?
            .send()
            .await
            .map(drop)
            .map_err(|e| format!("S3 manifest: {}", aws_sdk_s3::error::DisplayErrorContext(&e)))
    }

    /// Every object under `prefix`, page by page (Marker).
    pub async fn list(&self, prefix: &str) -> Result<Vec<Object>, String> {
        let mut out = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let page = self
                .client
                .list_objects()
                .bucket(&self.bucket)
                .prefix(prefix)
                .set_marker(marker.clone())
                .send()
                .await
                .map_err(|e| format!("S3 list: {}", aws_sdk_s3::error::DisplayErrorContext(&e)))?;
            let objects: Vec<Object> = page
                .contents()
                .iter()
                .map(|o| Object { key: o.key().unwrap_or_default().to_owned(), size: o.size().map(|s| s as u64) })
                .collect();
            let last = objects.last().map(|o| o.key.clone());
            out.extend(objects);
            if !page.is_truncated().unwrap_or(false) {
                return Ok(out);
            }
            let next = page.next_marker().filter(|m| !m.is_empty()).map(str::to_owned).or(last);
            marker = Some(
                next.filter(|key| !key.is_empty() && marker.as_ref().is_none_or(|prev| key > prev))
                    .ok_or("S3 list: truncated page did not advance the marker")?,
            );
        }
    }

    pub async fn delete(&self, key: &str) -> Result<(), String> {
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map(drop)
            .map_err(|e| format!("S3 delete: {}", aws_sdk_s3::error::DisplayErrorContext(&e)))
    }

    /// A presigned GET of `key`, valid `expires` seconds, on the public endpoint; `download` makes it an
    /// attachment with that file name.
    pub async fn presigned_get(&self, key: &str, expires: u64, download: Option<&str>) -> Result<String, String> {
        let mut get = self.public.get_object().bucket(&self.bucket).key(key);
        if let Some(name) = download {
            get = get
                .response_content_disposition(format!("attachment; filename=\"{name}\""))
                .response_content_type("application/octet-stream");
        }
        let presigning = PresigningConfig::expires_in(Duration::from_secs(expires))
            .map_err(|_| "Invalid recording URL expiration")?;
        get.presigned(presigning)
            .await
            .map(|request| request.uri().to_owned())
            .map_err(|_| "Could not sign recording URL".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn automatic_recordings_use_aws_without_enabling_the_recordings_browser() {
        let vars = [
            ("SECRET_KEY", "test"),
            ("LIVEKIT_RECORDING_S3_BUCKET", "rec"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "example"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "example"),
        ];
        let mut config = Config::load(crate::config::Env::new(
            vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        ))
        .unwrap();
        for (configured, region) in [(None, "us-east-1"), (Some("eu-west-1"), "eu-west-1")] {
            if let Some(value) = configured {
                config.raw.insert("LIVEKIT_RECORDING_S3_REGION".into(), value.into());
                config.raw.insert("LIVEKIT_RECORDING_S3_ENDPOINT".into(), String::new());
            }
            let upload = crate::livekit::s3_upload(&config);
            assert_eq!(upload.region, region);
            assert!(upload.endpoint.is_empty() && upload.force_path_style);
            assert!(Bucket::from_config(&config).is_none());
            let bucket = Bucket::for_manifest(&config).await.unwrap();
            let signed = bucket
                .manifest_request("session/manifest.json", &serde_json::json!({}))
                .unwrap()
                .presigned(PresigningConfig::expires_in(Duration::from_secs(60)).unwrap())
                .await
                .unwrap();
            let url = reqwest::Url::parse(signed.uri()).unwrap();
            assert_eq!(url.path(), "/rec/session/manifest.json");
            let host = url.host_str().unwrap();
            assert!(
                host == format!("s3.{region}.amazonaws.com") || (region == "us-east-1" && host == "s3.amazonaws.com")
            );
        }
        config.raw.remove("LIVEKIT_RECORDING_S3_SECRET_KEY");
        assert!(Bucket::for_manifest(&config).await.is_none());
    }

    #[tokio::test]
    #[ignore = "run in an isolated process with synthetic AWS_ACCESS_KEY_ID=manifest-fixture and AWS_SECRET_ACCESS_KEY=fixture"]
    async fn ambient_credentials_sign_only_the_automatic_manifest() {
        assert!(std::env::var("AWS_SECRET_ACCESS_KEY").is_ok_and(|key| key == "fixture"));
        assert!(std::env::var("AWS_ACCESS_KEY_ID").is_ok_and(|key| key == "manifest-fixture"));
        let config = Config::load(crate::config::Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("LIVEKIT_RECORDING_S3_BUCKET".into(), "rec".into()),
                ("LIVEKIT_RECORDING_S3_REGION".into(), "us-east-1".into()),
                ("LIVEKIT_RECORDING_S3_ENDPOINT".into(), "https://storage.invalid".into()),
            ]
            .into(),
        ))
        .unwrap();
        let upload = crate::livekit::s3_upload(&config);
        assert!(upload.access_key.is_empty() && upload.secret.is_empty() && upload.session_token.is_empty());
        assert!(Bucket::from_config(&config).is_none());
        assert!(Bucket::for_download(&config).is_none());
        let bucket = Bucket::for_manifest(&config).await.unwrap();
        let signed = bucket
            .manifest_request("auto-recordings/session/manifest.json", &serde_json::json!({}))
            .unwrap()
            .presigned(PresigningConfig::expires_in(Duration::from_secs(60)).unwrap())
            .await
            .unwrap();
        let url = reqwest::Url::parse(signed.uri()).unwrap();
        assert!(
            url.query_pairs().any(|(key, value)| key == "X-Amz-Credential" && value.starts_with("manifest-fixture/"))
        );
    }

    #[tokio::test]
    async fn a_manifest_is_pretty_json_in_the_recordings_bucket_even_without_an_explicit_region() {
        let vars = [
            ("SECRET_KEY", "test"),
            ("LIVEKIT_RECORDING_S3_ENDPOINT", "https://storage.invalid"),
            ("LIVEKIT_RECORDING_S3_BUCKET", "rec"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "example"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "example"),
        ];
        let config = Config::load(crate::config::Env::new(
            vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        ))
        .unwrap();
        assert!(Bucket::from_config(&config).is_none());
        let bucket = Bucket::for_manifest(&config).await.unwrap();
        let key = "auto-recordings/session/manifest.json";
        let request = bucket.manifest_request(key, &serde_json::json!({"tracks":[]})).unwrap();
        assert_eq!(request.get_bucket().as_deref(), Some("rec"));
        assert_eq!(request.get_key().as_deref(), Some(key));
        assert_eq!(request.get_content_type().as_deref(), Some("application/json"));
        assert_eq!(request.get_body().as_ref().unwrap().bytes().unwrap(), b"{\n  \"tracks\": []\n}");
    }

    #[tokio::test]
    async fn urls_are_signed_on_the_public_endpoint_and_downloads_are_attachments() {
        let raw = [
            ("ENDPOINT", "http://minio:9000"),
            ("CDN_ENDPOINT", "https://cdn.test"),
            ("BUCKET", "rec"),
            ("REGION", "us-east-1"),
            ("ACCESS_KEY", "a"),
            ("SECRET_KEY", "s"),
        ];
        let mut config =
            Config::load(crate::config::Env::new([("SECRET_KEY".to_owned(), "x".to_owned())].into_iter().collect()))
                .unwrap();
        for (k, v) in raw {
            config.raw.insert(format!("LIVEKIT_RECORDING_S3_{k}"), v.to_owned());
        }
        let b = Bucket::from_config(&config).unwrap();
        let url = b
            .presigned_get("u/recording-2026-10-17T09:15:11.mp4", 7200, Some("recording-2026-10-17T09:15:11.mp4"))
            .await
            .unwrap();
        assert!(url.starts_with("https://cdn.test/rec/u/recording-2026-10-17T09%3A15%3A11.mp4?"), "{url}");
        assert!(url.contains("X-Amz-Expires=7200") && url.contains("X-Amz-Signature="), "{url}");
        assert!(url.contains("response-content-disposition=attachment"), "{url}");
        let poster = b.presigned_get("u/thumbnail-x_1.jpg", 3600, None).await.unwrap();
        assert!(!poster.contains("response-content-disposition"), "{poster}");
    }
}
