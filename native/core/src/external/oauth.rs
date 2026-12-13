use super::{check, remote_error, Account, Http, Provider, Result, SyncError};
use crate::{cloud::http::Resp, httpd, i18n::tr, tasks};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::{sync::mpsc, time::Duration};
use url::{form_urlencoded, Url};

const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.app.created";
const MICROSOFT_SCOPE: &str = "https://graph.microsoft.com/Calendars.ReadWrite offline_access";

fn wrong_client() -> SyncError {
    SyncError::config(tr("Google 无法验证登录配置，请使用 FluentCal 正式安装包。"))
}

fn missing_secret() -> SyncError {
    SyncError::config(tr("此版本未包含 Google 登录配置，请使用 FluentCal 正式安装包。"))
}

fn missing_microsoft_client() -> SyncError {
    SyncError::config(tr("此版本未提供 Outlook 自动同步，请选择一次性导入或使用正式安装包。"))
}

fn valid_field(value: &str) -> bool {
    value.len() <= 512 && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn check_client_id(id: &str) -> Result<()> {
    let Some(prefix) = id.strip_suffix(".apps.googleusercontent.com") else { return Err(wrong_client()) };
    if prefix.is_empty() || !valid_field(id) { return Err(wrong_client()); }
    Ok(())
}

pub(super) fn check_google_client(id: &str, secret: &str) -> Result<()> {
    check_client_id(id)?;
    if secret.is_empty() { return Err(missing_secret()); }
    if !valid_field(secret) {
        return Err(wrong_client());
    }
    Ok(())
}

fn bundled_secret(id: &str) -> Option<&'static str> {
    super::desktop::bundled().filter(|client| client.client_id == id).map(|client| client.client_secret.as_str())
}

pub fn google_client_ready() -> bool {
    super::desktop::bundled().is_some()
}

fn check_microsoft_client_id(id: &str) -> Result<()> {
    let valid = id.len() == 36 && id.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
    });
    if !valid || id == "00000000-0000-0000-0000-000000000000" {
        return Err(missing_microsoft_client());
    }
    Ok(())
}

pub fn microsoft_client_ready() -> bool {
    option_env!("FLUENTCAL_MICROSOFT_CLIENT_ID").is_some_and(|id| check_microsoft_client_id(id).is_ok())
}

fn microsoft_client(account: &Account) -> Result<&str> {
    check_microsoft_client_id(&account.login)?;
    Ok(&account.login)
}

fn google_secret(account: &Account) -> Result<&str> {
    if account.secret.is_empty() {
        return bundled_secret(&account.login).ok_or_else(missing_secret);
    }
    check_google_client(&account.login, &account.secret)?;
    Ok(&account.secret)
}

fn denied() -> SyncError {
    SyncError::auth(tr("授权未完成或已过期，请检查应用配置并重新连接"))
}

#[derive(Debug, Eq, PartialEq)]
enum Callback {
    Code(String),
    Denied,
    Failed,
}

fn callback(target: &str, state: &str) -> Option<Callback> {
    let query = target.strip_prefix("/?")?;
    let pairs: std::collections::HashMap<_, _> = form_urlencoded::parse(query.as_bytes()).collect();
    if pairs.get("state")? != state { return None; }
    Some(match pairs.get("error").map(|value| value.as_ref()) {
        Some("access_denied") => Callback::Denied,
        Some(_) => Callback::Failed,
        None => Callback::Code(pairs.get("code").filter(|value| !value.is_empty())?.to_string()),
    })
}

pub(super) trait TokenHttp {
    fn post_form(&self, endpoint: &str, body: String) -> Result<Resp>;
}

impl TokenHttp for Http {
    fn post_form(&self, endpoint: &str, body: String) -> Result<Resp> {
        self.send("POST", endpoint, &[("Content-Type", "application/x-www-form-urlencoded".into())], Some(body.into_bytes()))
    }
}

pub(super) fn authorize(http: &impl TokenHttp, account: &mut Account, open: impl FnOnce(String)) -> Result<String> {
    let google = account.info.provider == Provider::Google;
    if google { google_secret(account)?; } else { microsoft_client(account)?; }
    let state = tasks::uid();
    let verifier = format!("{}{}", tasks::uid(), tasks::uid());
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let expected = state.clone();
    let (sender, receiver) = mpsc::sync_channel(1);
    let server = httpd::listen("127.0.0.1:0", "calendar-auth", httpd::Limits::new(0, 4), move |request| {
        if request.method != "GET" || !request.peer.ip().is_loopback() { return httpd::Response::new(400); }
        let Some(code) = callback(&request.url, &expected) else { return httpd::Response::new(400) };
        let mut reply = httpd::Response::new(200);
        reply.headers = vec![("Content-Type", "text/plain; charset=UTF-8".into()), ("Cache-Control", "no-store".into()), ("Referrer-Policy", "no-referrer".into())];
        reply.body = tr("请返回 FluentCal 查看日历连接结果，可以关闭此页。").as_bytes().to_vec();
        let sender = sender.clone();
        reply.sent = Some(Box::new(move || { let _ = sender.try_send(code); }));
        reply
    }).map_err(|_| denied())?;
    let host = if google { "127.0.0.1" } else { "localhost" };
    let redirect = format!("http://{host}:{}/", server.addr.port());
    let endpoint = if google { "https://accounts.google.com/o/oauth2/v2/auth" } else { "https://login.microsoftonline.com/common/oauth2/v2.0/authorize" };
    let mut url = Url::parse(endpoint).unwrap();
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"), ("client_id", &account.login), ("redirect_uri", &redirect),
        ("scope", if google { GOOGLE_SCOPE } else { MICROSOFT_SCOPE }), ("state", &state),
        ("code_challenge", &challenge), ("code_challenge_method", "S256"),
    ]);
    if google {
        url.query_pairs_mut().append_pair("prompt", "consent").append_pair("access_type", "offline");
    } else {
        url.query_pairs_mut().append_pair("prompt", "select_account");
    }
    open(url.into());
    let outcome = receiver.recv_timeout(Duration::from_secs(180)).map_err(|_| SyncError::auth(tr("浏览器授权超时，请重试并在 3 分钟内完成授权。")))?;
    drop(server);
    let code = match outcome {
        Callback::Code(code) => code,
        Callback::Denied if google => return Err(SyncError::auth(tr("Google 返回了拒绝访问。可能已取消授权，或当前账号尚未获准使用。"))),
        Callback::Failed if google => return Err(SyncError::auth(tr("Google 登录未完成，请查看浏览器中的提示后重试。"))),
        Callback::Denied => return Err(SyncError::auth(tr("Microsoft 未授予日历访问权限。请重新登录并允许访问日历。"))),
        Callback::Failed => return Err(SyncError::auth(tr("Microsoft 登录未完成，请查看浏览器中的提示后重试。"))),
    };
    token(http, account, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &redirect), ("code_verifier", &verifier)])
}

pub(super) fn refresh(http: &impl TokenHttp, account: &mut Account) -> Result<String> {
    let refresh = account.refresh.clone();
    token(http, account, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)])
}

fn token(http: &impl TokenHttp, account: &mut Account, args: &[(&str, &str)]) -> Result<String> {
    let google = account.info.provider == Provider::Google;
    let endpoint = if google { "https://oauth2.googleapis.com/token" } else { "https://login.microsoftonline.com/common/oauth2/v2.0/token" };
    let mut form = form_urlencoded::Serializer::new(String::new());
    let client_id = if google { &account.login } else { microsoft_client(account)? };
    form.extend_pairs(args.iter().copied()).append_pair("client_id", client_id);
    if google { form.append_pair("client_secret", google_secret(account)?); }
    let response = http.post_form(endpoint, form.finish())?;
    if matches!(response.status, 400 | 401 | 403) {
        if google {
            let data = response.json().unwrap_or_default();
            match data["error"].as_str() {
                Some("invalid_request") if data["error_description"].as_str().is_some_and(|reason| reason.contains("client_secret")) => return Err(missing_secret()),
                Some("invalid_client" | "unauthorized_client" | "redirect_uri_mismatch" | "invalid_request") => return Err(wrong_client()),
                Some("invalid_grant") if !account.refresh.is_empty() => return Err(SyncError::auth(tr("Google 授权已过期或被撤销，请重新授权。测试模式下授权通常只保留 7 天。"))),
                Some("invalid_grant") => return Err(SyncError::auth(tr("本次 Google 授权码已失效，请重新登录并在 3 分钟内完成授权。"))),
                _ => return Err(SyncError::auth(tr("已收到浏览器回调，但未能完成 Google 登录。请稍后重试。"))),
            }
        }
        let data = response.json().unwrap_or_default();
        return Err(match data["error"].as_str() {
            Some("invalid_client" | "unauthorized_client" | "invalid_scope" | "redirect_uri_mismatch") =>
                SyncError::config(tr("Microsoft 无法验证 FluentCal 的登录配置。请更新应用或联系开发者。")),
            Some("invalid_grant") if !account.refresh.is_empty() => SyncError::auth(tr("Microsoft 授权已过期或被撤销，请重新授权。")),
            _ => SyncError::auth(tr("Microsoft 登录未完成，请查看浏览器中的提示后重试。")),
        });
    }
    check(response.status)?;
    let value = response.json().ok_or_else(remote_error)?;
    let access = value["access_token"].as_str().filter(|token| !token.is_empty()).ok_or_else(remote_error)?;
    if let Some(refresh) = value["refresh_token"].as_str().filter(|token| !token.is_empty()) { account.refresh = refresh.to_owned(); }
    if account.refresh.is_empty() {
        if google { return Err(SyncError::auth(tr("Google 未提供持续同步所需的授权，请重新登录。"))); }
        return Err(SyncError::auth(tr("Microsoft 未提供持续同步所需的授权，请重新登录。")));
    }
    Ok(access.to_owned())
}

#[test]
fn checks_state_and_decodes_callback() {
    assert_eq!(callback("/?code=foo%2Bbar&state=ok", "ok"), Some(Callback::Code("foo+bar".into())));
    assert_eq!(callback("/?state=other&code=foo", "ok"), None);
    assert_eq!(callback("/?state=ok&code=", "ok"), None);
    assert_eq!(callback("/?state=ok&error=access_denied", "ok"), Some(Callback::Denied));
    assert_eq!(callback("/?state=ok&error=server_error&code=foo", "ok"), Some(Callback::Failed));
}

#[test]
fn microsoft_public_client_id_must_be_a_guid() {
    assert!(check_microsoft_client_id("12345678-1234-abcd-0000-123456789abc").is_ok());
    assert!(check_microsoft_client_id("").is_err());
    assert!(check_microsoft_client_id("00000000-0000-0000-0000-000000000000").is_err());
    assert!(check_microsoft_client_id("not-an-id").is_err());
    assert!(check_microsoft_client_id("12345678.1234.abcd.0000.123456789abc").is_err());
}
