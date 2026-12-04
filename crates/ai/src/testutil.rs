//! Tiny scripted HTTP mock server for tests (never touches the real network).

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

pub struct MockResponse {
    pub status: u16,
    pub body: String,
    pub delay: Duration,
}

impl MockResponse {
    pub fn json(status: u16, v: serde_json::Value) -> Self {
        Self {
            status,
            body: v.to_string(),
            delay: Duration::ZERO,
        }
    }
    pub fn text(status: u16, s: &str) -> Self {
        Self {
            status,
            body: s.into(),
            delay: Duration::ZERO,
        }
    }
    pub fn delayed(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }
}

pub struct MockServer {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    /// `handler(request, zero_based_index)` produces the response.
    pub fn start(handler: impl Fn(&Recorded, usize) -> MockResponse + Send + 'static) -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let url = format!("http://{}", server.server_addr().to_ip().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (s2, r2) = (server.clone(), requests.clone());
        let handle = std::thread::spawn(move || {
            for mut rq in s2.incoming_requests() {
                let mut body = String::new();
                let _ = std::io::Read::read_to_string(rq.as_reader(), &mut body);
                let rec = Recorded {
                    method: rq.method().to_string(),
                    path: rq.url().to_string(),
                    headers: rq.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect(),
                    body,
                };
                let idx = {
                    let mut g = r2.lock().unwrap();
                    g.push(rec.clone());
                    g.len() - 1
                };
                let resp = handler(&rec, idx);
                if !resp.delay.is_zero() {
                    std::thread::sleep(resp.delay);
                }
                let response = tiny_http::Response::from_string(resp.body)
                    .with_status_code(resp.status)
                    .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
                let _ = rq.respond(response);
            }
        });
        Self {
            url,
            requests,
            server,
            handle: Some(handle),
        }
    }

    pub fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

/// An [`LlmClient`](crate::llm::LlmClient) that returns scripted replies in order
/// (the last one repeats) and records every request.
pub struct ScriptedLlm {
    replies: Mutex<Vec<String>>,
    pub requests: Mutex<Vec<crate::llm::LlmRequest>>,
}

impl ScriptedLlm {
    pub fn new(replies: &[&str]) -> Self {
        Self {
            replies: Mutex::new(replies.iter().map(|s| s.to_string()).collect()),
            requests: Mutex::new(Vec::new()),
        }
    }
}

impl crate::llm::LlmClient for ScriptedLlm {
    fn complete(&self, req: &crate::llm::LlmRequest) -> premiere_core::Result<String> {
        self.requests.lock().unwrap().push(req.clone());
        let mut r = self.replies.lock().unwrap();
        if r.len() > 1 {
            Ok(r.remove(0))
        } else {
            r.first()
                .cloned()
                .ok_or_else(|| premiere_core::Error::Network("no scripted reply".into()))
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
