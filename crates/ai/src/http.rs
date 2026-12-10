//! Small blocking JSON-over-HTTP helper shared by every network client in
//! this crate: retries with exponential backoff on 429/5xx and transport
//! errors, error mapping onto [`premiere_core::Error`], and no logging of
//! credentials.

use premiere_core::{Error, Result};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct HttpOptions {
    pub timeout: Duration,
    /// Number of *additional* attempts after the first one.
    pub max_retries: u32,
    /// Delay before the first retry; doubles on every further retry.
    pub backoff: Duration,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            max_retries: 3,
            backoff: Duration::from_millis(800),
        }
    }
}

pub(crate) fn agent(opts: &HttpOptions) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(opts.timeout)
        .timeout_connect(Duration::from_secs(15))
        .build()
}

/// Maps a non-success HTTP status to the workspace error type.
pub(crate) fn status_error(what: &str, status: u16, body: &str) -> Error {
    let snippet: String = body.chars().take(300).collect();
    match status {
        401 | 403 => Error::Auth(format!("{what}: HTTP {status}: {snippet}")),
        _ => Error::Network(format!("{what}: HTTP {status}: {snippet}")),
    }
}

fn retryable(status: u16) -> bool {
    status == 429 || status == 408 || (500..600).contains(&status)
}

/// Sends a request with an optional JSON body and returns the status and raw
/// body text. Retries on 429/5xx and transport errors. Header values are never
/// logged or included in errors.
pub(crate) fn send(
    agent: &ureq::Agent,
    opts: &HttpOptions,
    what: &str,
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&Value>,
) -> Result<(u16, String)> {
    let mut attempt = 0u32;
    loop {
        let mut req = agent.request(method, url);
        for (k, v) in headers {
            req = req.set(k, v);
        }
        let result = match body {
            Some(b) => req.send_json(b.clone()),
            None => req.call(),
        };
        let outcome: std::result::Result<(u16, String), String> = match result {
            Ok(resp) => {
                let status = resp.status();
                match resp.into_string() {
                    Ok(text) => Ok((status, text)),
                    Err(e) => Err(format!("reading response: {e}")),
                }
            }
            Err(ureq::Error::Status(status, resp)) => Ok((status, resp.into_string().unwrap_or_default())),
            Err(ureq::Error::Transport(t)) => Err(t.to_string()),
        };
        match outcome {
            Ok((status, text)) if (200..300).contains(&status) => return Ok((status, text)),
            Ok((status, text)) => {
                if !(retryable(status) && attempt < opts.max_retries) {
                    return Err(status_error(what, status, &text));
                }
            }
            Err(msg) => {
                if attempt >= opts.max_retries {
                    return Err(Error::Network(format!("{what}: {msg}")));
                }
            }
        }
        std::thread::sleep(opts.backoff.saturating_mul(1 << attempt.min(6)));
        attempt += 1;
    }
}

/// POST a JSON body and parse the JSON response.
pub(crate) fn post_json(
    agent: &ureq::Agent,
    opts: &HttpOptions,
    what: &str,
    url: &str,
    headers: &[(&str, String)],
    body: &Value,
) -> Result<Value> {
    let (_, text) = send(agent, opts, what, "POST", url, headers, Some(body))?;
    serde_json::from_str(&text).map_err(|e| Error::Network(format!("{what}: invalid JSON response: {e}")))
}

pub(crate) fn trim_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}
