//! Google OAuth 2.0 for desktop apps: authorization code + PKCE with a
//! loopback redirect (RFC 8252), refresh-token storage and an access-token cache.

use super::{GoogleEndpoints, SCOPES};
use crate::util::{agent, http_err, random_bytes};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use premiere_core::{CancelToken, Error, GoogleConfig, Progress, ProgressUpdate, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Callback that opens the consent URL in a browser.
pub type OpenBrowser = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;
type ConfigListener = Arc<dyn Fn(&GoogleConfig) + Send + Sync>;

/// Access tokens closer than this to their expiry are refreshed.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

struct CachedToken {
    value: String,
    expires_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct UserInfo {
    #[serde(default)]
    email: String,
}

/// OAuth state shared by the Drive and Photos sources.
pub struct GoogleAuth {
    config: Mutex<GoogleConfig>,
    endpoints: GoogleEndpoints,
    agent: ureq::Agent,
    token: Mutex<Option<CachedToken>>,
    open_browser: OpenBrowser,
    listener: Mutex<Option<ConfigListener>>,
    connect_timeout: Duration,
}

/// `code_challenge` for a PKCE verifier (method `S256`).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl GoogleAuth {
    pub fn new(config: GoogleConfig) -> Self {
        Self::with_endpoints(config, GoogleEndpoints::default())
    }

    pub fn with_endpoints(config: GoogleConfig, endpoints: GoogleEndpoints) -> Self {
        Self {
            config: Mutex::new(config),
            endpoints,
            agent: agent(),
            token: Mutex::new(None),
            open_browser: Arc::new(|url| open::that(url).map_err(|e| Error::Other(anyhow::anyhow!("cannot open browser: {e}")))),
            listener: Mutex::new(None),
            connect_timeout: Duration::from_secs(300),
        }
    }

    /// Replaces the "open browser" callback (default: the `open` crate).
    pub fn with_browser_opener(mut self, opener: OpenBrowser) -> Self {
        self.open_browser = opener;
        self
    }

    /// How long `connect` waits for the user to finish in the browser.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Registers a callback invoked whenever the stored credentials change
    /// (connect / disconnect) so the caller can persist `AppConfig`.
    pub fn on_config_changed(&self, f: impl Fn(&GoogleConfig) + Send + Sync + 'static) {
        *self.listener.lock().unwrap() = Some(Arc::new(f));
    }

    pub fn endpoints(&self) -> &GoogleEndpoints {
        &self.endpoints
    }

    /// Snapshot of the current credentials.
    pub fn config(&self) -> GoogleConfig {
        self.config.lock().unwrap().clone()
    }

    pub fn is_configured(&self) -> bool {
        !self.config.lock().unwrap().client_id.trim().is_empty()
    }

    pub fn is_connected(&self) -> bool {
        self.is_configured() && !self.config.lock().unwrap().refresh_token.is_empty()
    }

    fn notify(&self) {
        let cfg = self.config();
        if let Some(l) = self.listener.lock().unwrap().clone() {
            l(&cfg);
        }
    }

    /// Forgets the refresh token and cached access token.
    pub fn disconnect(&self) {
        {
            let mut c = self.config.lock().unwrap();
            c.refresh_token.clear();
            c.account_email.clear();
        }
        *self.token.lock().unwrap() = None;
        self.notify();
    }

    /// Builds the consent URL.
    pub(crate) fn consent_url(&self, redirect_uri: &str, state: &str, challenge: &str) -> Result<String> {
        let cfg = self.config();
        let mut url = url::Url::parse(&self.endpoints.auth_url).map_err(|e| Error::Invalid(format!("bad auth url: {e}")))?;
        url.query_pairs_mut()
            .append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", &SCOPES.join(" "))
            .append_pair("state", state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        Ok(url.into())
    }

    /// Runs the interactive flow: opens the browser, waits for the loopback
    /// redirect, exchanges the code and stores refresh token + account e-mail.
    pub fn connect(&self, progress: Progress, cancel: CancelToken) -> Result<()> {
        if !self.is_configured() {
            return Err(Error::NotConfigured("Google OAuth client id is not set".into()));
        }
        let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| Error::Network(format!("cannot start loopback listener: {e}")))?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or_else(|| Error::Network("loopback listener has no IP address".into()))?;
        let redirect_uri = format!("http://127.0.0.1:{port}");

        let verifier = URL_SAFE_NO_PAD.encode(random_bytes::<32>());
        let state = URL_SAFE_NO_PAD.encode(random_bytes::<16>());
        let consent = self.consent_url(&redirect_uri, &state, &pkce_challenge(&verifier))?;

        progress(ProgressUpdate::new(0.1, "connect", "Opening the browser to sign in to Google"));
        (self.open_browser)(&consent)?;
        progress(ProgressUpdate::new(
            0.3,
            "connect",
            "Waiting for you to approve access in the browser",
        ));

        let deadline = Instant::now() + self.connect_timeout;
        let code = loop {
            cancel.check()?;
            if Instant::now() >= deadline {
                return Err(Error::Auth("timed out waiting for the Google sign-in".into()));
            }
            let Some(req) = server.recv_timeout(Duration::from_millis(100)).map_err(Error::Io)? else {
                continue;
            };
            match parse_redirect(req.url(), &state) {
                Redirect::Ignore => {
                    let _ = req.respond(tiny_http::Response::from_string("not found").with_status_code(404));
                }
                Redirect::BadState => {
                    let _ = req.respond(page("Sign-in rejected", "The state parameter did not match.").with_status_code(400));
                }
                Redirect::Error(e) => {
                    let _ = req.respond(page("Sign-in failed", "You can close this window and return to PremiereAI."));
                    return Err(Error::Auth(format!("Google sign-in failed: {e}")));
                }
                Redirect::Code(code) => {
                    let _ = req.respond(page("Signed in", "You can close this window and return to PremiereAI."));
                    break code;
                }
            }
        };
        drop(server);

        progress(ProgressUpdate::new(0.6, "connect", "Exchanging the authorization code"));
        let cfg = self.config();
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", cfg.client_id.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        if !cfg.client_secret.is_empty() {
            form.push(("client_secret", cfg.client_secret.as_str()));
        }
        let tok: TokenResponse = self
            .agent
            .post(&self.endpoints.token_url)
            .send_form(&form)
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Auth(format!("bad token response: {e}")))?;
        let refresh = tok
            .refresh_token
            .clone()
            .filter(|r| !r.is_empty())
            .ok_or_else(|| Error::Auth("Google did not return a refresh token".into()))?;
        self.store_access(&tok);

        progress(ProgressUpdate::new(0.85, "connect", "Reading account details"));
        let email = self.fetch_email(&tok.access_token).unwrap_or_default();
        {
            let mut c = self.config.lock().unwrap();
            c.refresh_token = refresh;
            c.account_email = email;
        }
        self.notify();
        progress(ProgressUpdate::new(1.0, "connect", "Connected to Google"));
        Ok(())
    }

    fn fetch_email(&self, access_token: &str) -> Result<String> {
        let info: UserInfo = self
            .agent
            .get(&self.endpoints.userinfo_url)
            .set("Authorization", &format!("Bearer {access_token}"))
            .call()
            .map_err(http_err)?
            .into_json()
            .map_err(|e| Error::Network(format!("bad userinfo response: {e}")))?;
        Ok(info.email)
    }

    fn store_access(&self, tok: &TokenResponse) {
        let ttl = Duration::from_secs(tok.expires_in.unwrap_or(3600));
        *self.token.lock().unwrap() = Some(CachedToken {
            value: tok.access_token.clone(),
            expires_at: Instant::now() + ttl,
        });
    }

    /// A valid access token, refreshed when it is about to expire.
    pub fn access_token(&self) -> Result<String> {
        let mut guard = self.token.lock().unwrap();
        if let Some(t) = guard.as_ref().filter(|t| t.expires_at > Instant::now() + EXPIRY_MARGIN) {
            return Ok(t.value.clone());
        }
        let cfg = self.config();
        if cfg.refresh_token.is_empty() {
            return Err(Error::Auth("not connected to Google".into()));
        }
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", cfg.refresh_token.as_str()),
            ("client_id", cfg.client_id.as_str()),
        ];
        if !cfg.client_secret.is_empty() {
            form.push(("client_secret", cfg.client_secret.as_str()));
        }
        let tok: TokenResponse = self
            .agent
            .post(&self.endpoints.token_url)
            .send_form(&form)
            .map_err(|e| match http_err(e) {
                // `invalid_grant`: the refresh token was revoked or expired.
                Error::Network(m) if m.starts_with("HTTP 400") => Error::Auth(format!("Google sign-in expired, reconnect ({m})")),
                other => other,
            })?
            .into_json()
            .map_err(|e| Error::Auth(format!("bad token response: {e}")))?;
        let ttl = Duration::from_secs(tok.expires_in.unwrap_or(3600));
        *guard = Some(CachedToken {
            value: tok.access_token.clone(),
            expires_at: Instant::now() + ttl,
        });
        Ok(tok.access_token)
    }

    /// `Authorization` header value for API calls.
    pub(crate) fn bearer(&self) -> Result<String> {
        Ok(format!("Bearer {}", self.access_token()?))
    }
}

enum Redirect {
    /// Unrelated request (favicon ...).
    Ignore,
    BadState,
    Error(String),
    Code(String),
}

fn parse_redirect(request_url: &str, expected_state: &str) -> Redirect {
    let Ok(url) = url::Url::parse(&format!("http://127.0.0.1{request_url}")) else {
        return Redirect::Ignore;
    };
    let mut state = None;
    let mut code = None;
    let mut error = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "state" => state = Some(v.into_owned()),
            "code" => code = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }
    if state.is_none() && code.is_none() && error.is_none() {
        return Redirect::Ignore;
    }
    if !state
        .as_deref()
        .is_some_and(|s| crate::util::ct_eq(s.as_bytes(), expected_state.as_bytes()))
    {
        return Redirect::BadState;
    }
    match (error, code) {
        (Some(e), _) => Redirect::Error(e),
        (None, Some(c)) if !c.is_empty() => Redirect::Code(c),
        _ => Redirect::Ignore,
    }
}

fn page(title: &str, body: &str) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    let html = format!(
        "<!doctype html><meta charset=utf-8><title>{title}</title>\
         <body style=\"font-family:sans-serif;text-align:center;margin-top:4em\"><h2>{title}</h2><p>{body}</p></body>"
    );
    tiny_http::Response::from_string(html).with_header("Content-Type: text/html; charset=utf-8".parse::<tiny_http::Header>().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_example() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn redirect_parsing() {
        assert!(matches!(parse_redirect("/favicon.ico", "s"), Redirect::Ignore));
        assert!(matches!(parse_redirect("/?code=abc&state=bad", "s"), Redirect::BadState));
        assert!(matches!(parse_redirect("/?code=abc", "s"), Redirect::BadState));
        assert!(matches!(parse_redirect("/?error=access_denied&state=s", "s"), Redirect::Error(e) if e == "access_denied"));
        assert!(matches!(parse_redirect("/?code=abc%2F1&state=s", "s"), Redirect::Code(c) if c == "abc/1"));
    }
}
