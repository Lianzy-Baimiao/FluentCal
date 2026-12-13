use super::{digest, oauth};
use serde::Deserialize;
use std::{fs, path::Path, sync::LazyLock};

const CLIENT_ID_SHA256: &str = "e4e45376241e6127f99099937c0f438ebed5ed999573697ab7d7e7b0856eb3d8";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    installed: Desktop,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Desktop {
    project_id: String,
    pub client_id: String,
    pub client_secret: String,
    auth_uri: String,
    token_uri: String,
    redirect_uris: Vec<String>,
    #[serde(rename = "auth_provider_x509_cert_url")]
    _cert: Option<String>,
}

fn parse(bytes: &[u8], expected_id_hash: &str) -> Option<Desktop> {
    let client = serde_json::from_slice::<Configuration>(bytes).ok()?.installed;
    if client.project_id != "fluentcal"
        || digest(client.client_id.as_bytes()) != expected_id_hash
        || !client.client_secret.starts_with("GOCSPX-")
        || client.client_secret.len() < 24
        || oauth::check_google_client(&client.client_id, &client.client_secret).is_err()
        || !matches!(client.auth_uri.as_str(), "https://accounts.google.com/o/oauth2/auth" | "https://accounts.google.com/o/oauth2/v2/auth")
        || client.token_uri != "https://oauth2.googleapis.com/token"
        || !client.redirect_uris.iter().any(|url| matches!(url.as_str(), "http://localhost" | "http://localhost/"))
    {
        return None;
    }
    Some(client)
}

fn load(path: &Path) -> Option<Desktop> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 { return None; }
    parse(&fs::read(path).ok()?, CLIENT_ID_SHA256)
}

pub fn validate_google_desktop(path: &Path) -> bool {
    load(path).is_some()
}

pub(super) fn bundled() -> Option<&'static Desktop> {
    static CONFIGURATION: LazyLock<Option<Desktop>> = LazyLock::new(|| {
        let executable = std::env::current_exe().ok()?;
        load(&executable.with_file_name("google-desktop.json"))
    });
    CONFIGURATION.as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_accepts_the_matching_desktop_configuration() {
        let id = "123-test.apps.googleusercontent.com";
        let expected = digest(id.as_bytes());
        let desktop = json!({
            "project_id": "fluentcal", "client_id": id, "client_secret": format!("GOCSPX-{}", "x".repeat(28)),
            "auth_uri": "https://accounts.google.com/o/oauth2/auth", "token_uri": "https://oauth2.googleapis.com/token",
            "redirect_uris": ["http://localhost"]
        });
        let valid = json!({"installed": desktop});
        let accepts = |value: &serde_json::Value| parse(value.to_string().as_bytes(), &expected).is_some();
        assert!(accepts(&valid));
        assert!(parse(valid.to_string().as_bytes(), CLIENT_ID_SHA256).is_none());
        assert!(!accepts(&json!({"web": desktop})));
        assert!(!accepts(&json!({"installed": desktop, "refresh_token": "unrelated"})));
        for (key, value) in [
            ("project_id", "another"), ("client_id", "other.apps.googleusercontent.com"),
            ("client_secret", ""), ("client_secret", "masked"), ("access_token", "unrelated"),
            ("token_uri", "https://example.invalid"), ("auth_uri", "https://example.invalid"),
        ] {
            let mut changed = valid.clone();
            changed["installed"][key] = json!(value);
            assert!(!accepts(&changed), "{key}");
        }
    }
}
