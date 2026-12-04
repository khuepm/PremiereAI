//! AI generated overlay assets.
//!
//! * [`generate_transparent_image`]: PNG with a real alpha channel through the
//!   OpenAI Images API. **Claude has no image generation**, so this always
//!   uses the OpenAI key (`LlmConfig::openai_api_key`) whatever provider is
//!   selected for reasoning.
//! * [`generate_svg_overlay`]: the Claude-side alternative; any
//!   [`LlmClient`] authors an SVG with a transparent background. Rasterizing
//!   it (e.g. with `resvg`) is left to the app.

use crate::http::{self, HttpOptions};
use crate::llm::{LlmClient, LlmRequest};
use base64::Engine;
use premiere_core::{Error, LlmConfig, MediaAsset, MediaKind, Result, SourceRef};
use serde_json::json;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageSize {
    #[default]
    Square,
    Landscape,
    Portrait,
    Auto,
}

impl ImageSize {
    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Square => "1024x1024",
            Self::Landscape => "1536x1024",
            Self::Portrait => "1024x1536",
            Self::Auto => "auto",
        }
    }
}

/// Generates a PNG with a transparent background and registers it as a
/// [`MediaAsset`] (`has_alpha: true`, tags `ai`, `transparent`).
pub fn generate_transparent_image(cfg: &LlmConfig, prompt: &str, size: ImageSize, dest_dir: &Path) -> Result<MediaAsset> {
    TransparentImageGenerator::new(cfg)?.generate(prompt, size, dest_dir)
}

/// Same as [`generate_transparent_image`] with an overridable base URL and
/// HTTP options (used by tests).
pub struct TransparentImageGenerator {
    pub base_url: String,
    pub model: String,
    api_key: String,
    pub http: HttpOptions,
}

impl TransparentImageGenerator {
    pub fn new(cfg: &LlmConfig) -> Result<Self> {
        if cfg.openai_api_key.trim().is_empty() {
            return Err(Error::NotConfigured(
                "transparent image generation needs an OpenAI API key (Claude cannot generate images)".into(),
            ));
        }
        let base = std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| crate::llm::openai_default_base_url().into());
        Ok(Self {
            base_url: http::trim_base(&base),
            model: cfg.openai_image_model.clone(),
            api_key: cfg.openai_api_key.trim().into(),
            http: HttpOptions {
                timeout: std::time::Duration::from_secs(240),
                ..Default::default()
            },
        })
    }

    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = http::trim_base(url);
        self
    }

    pub fn with_http_options(mut self, opts: HttpOptions) -> Self {
        self.http = opts;
        self
    }

    pub fn generate(&self, prompt: &str, size: ImageSize, dest_dir: &Path) -> Result<MediaAsset> {
        if prompt.trim().is_empty() {
            return Err(Error::Invalid("empty image prompt".into()));
        }
        let body = json!({
            "model": self.model,
            "prompt": prompt,
            "size": size.as_api_str(),
            "background": "transparent",
            "output_format": "png",
            "n": 1,
        });
        let url = format!("{}/v1/images/generations", self.base_url);
        let headers = [
            ("Authorization", format!("Bearer {}", self.api_key)),
            ("Content-Type", "application/json".to_string()),
        ];
        let agent = http::agent(&self.http);
        let resp = http::post_json(&agent, &self.http, "openai images", &url, &headers, &body)?;
        let b64 = resp["data"][0]["b64_json"]
            .as_str()
            .ok_or_else(|| Error::Network("openai images: response has no b64_json".into()))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| Error::Network(format!("openai images: bad base64: {e}")))?;
        let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|e| Error::Invalid(format!("generated image is not a valid PNG: {e}")))?;
        if !img.color().has_alpha() {
            return Err(Error::Invalid(
                "the provider returned a PNG without an alpha channel; no transparent background".into(),
            ));
        }
        std::fs::create_dir_all(dest_dir)?;
        let id = premiere_core::new_id();
        let path = dest_dir.join(format!("ai-{}.png", &id[..8]));
        std::fs::write(&path, &bytes)?;
        let mut name: String = prompt.trim().chars().take(40).collect();
        if prompt.trim().chars().count() > 40 {
            name.push('…');
        }
        Ok(MediaAsset {
            id,
            name,
            kind: MediaKind::Image,
            path,
            source: SourceRef {
                provider: "ai".into(),
                remote_id: None,
            },
            duration_ms: None,
            width: Some(img.width()),
            height: Some(img.height()),
            has_alpha: true,
            tags: vec!["ai".into(), "transparent".into()],
            thumbnail: None,
        })
    }
}

const SVG_SYSTEM: &str = "You are an illustrator producing a single standalone SVG graphic used as a video overlay.\n\
Rules: output ONLY the <svg>...</svg> markup. The background MUST be transparent: do not draw a full-frame background rectangle. \
Include xmlns=\"http://www.w3.org/2000/svg\" and a viewBox. Use only shapes, paths, gradients and text with generic font families. \
No scripts, no external references (no href/xlink to URLs, no <image>, no <foreignObject>), no event attributes.";

/// Asks the model for an SVG overlay and returns validated SVG text.
pub fn generate_svg_overlay(client: &dyn LlmClient, prompt: &str) -> Result<String> {
    let req = LlmRequest::new(SVG_SYSTEM, format!("Draw: {prompt}"))
        .with_temperature(0.8)
        .with_max_tokens(6000);
    let text = client.complete(&req)?;
    validate_svg(&text)
}

/// Extracts and validates SVG markup: well-delimited, transparent root, no
/// active content or external references.
pub fn validate_svg(text: &str) -> Result<String> {
    let lower = text.to_ascii_lowercase();
    let start = lower
        .find("<svg")
        .ok_or_else(|| Error::Invalid("reply contains no <svg> element".into()))?;
    let end = lower.rfind("</svg>").ok_or_else(|| Error::Invalid("SVG is not closed".into()))? + "</svg>".len();
    if end <= start {
        return Err(Error::Invalid("malformed SVG".into()));
    }
    let mut svg = text[start..end].to_string();
    let l = svg.to_ascii_lowercase();
    for bad in ["<script", "<foreignobject", "<image", "javascript:", "<iframe", "<!entity"] {
        if l.contains(bad) {
            return Err(Error::Invalid(format!("SVG contains disallowed content ({bad})")));
        }
    }
    if l.contains("href=\"http") || l.contains("href='http") || l.contains("url(http") {
        return Err(Error::Invalid("SVG references external resources".into()));
    }
    // Event handler attributes (onclick=, onload= ...).
    let bytes = l.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i] == b'o' && bytes[i + 1] == b'n' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            let rest = &l[i + 2..];
            let name_len = rest.chars().take_while(|c| c.is_ascii_alphabetic()).count();
            if name_len > 0 && rest[name_len..].trim_start().starts_with('=') {
                return Err(Error::Invalid("SVG contains event handler attributes".into()));
            }
        }
    }
    let root_end = l.find('>').unwrap_or(l.len());
    let root = &l[..root_end];
    if root.contains("background")
        && !root.contains("background:none")
        && !root.contains("background: none")
        && !root.contains("transparent")
    {
        return Err(Error::Invalid("SVG root declares a background; it must be transparent".into()));
    }
    if !root.contains("xmlns") {
        svg = svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1);
    }
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{MockResponse, MockServer};
    use std::time::Duration;

    fn png_bytes(alpha: bool) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        if alpha {
            let mut img = image::RgbaImage::from_pixel(8, 6, image::Rgba([255, 0, 0, 255]));
            img.put_pixel(0, 0, image::Rgba([0, 0, 0, 0]));
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        } else {
            image::RgbImage::from_pixel(8, 6, image::Rgb([1, 2, 3]))
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
        }
        out.into_inner()
    }

    fn gen_for(srv: &MockServer) -> TransparentImageGenerator {
        let cfg = LlmConfig {
            openai_api_key: "sk-img".into(),
            ..Default::default()
        };
        TransparentImageGenerator::new(&cfg)
            .unwrap()
            .with_base_url(&srv.url)
            .with_http_options(HttpOptions {
                timeout: Duration::from_secs(5),
                max_retries: 0,
                backoff: Duration::from_millis(1),
            })
    }

    fn reply(bytes: &[u8]) -> MockResponse {
        MockResponse::json(
            200,
            json!({"data":[{"b64_json": base64::engine::general_purpose::STANDARD.encode(bytes)}]}),
        )
    }

    #[test]
    fn transparent_image_flow() {
        let png = png_bytes(true);
        let srv = MockServer::start(move |_, _| reply(&png));
        let dir = tempfile::tempdir().unwrap();
        let asset = gen_for(&srv).generate("a red balloon", ImageSize::Landscape, dir.path()).unwrap();
        assert!(asset.has_alpha);
        assert_eq!(asset.source.provider, "ai");
        assert_eq!(asset.tags, vec!["ai", "transparent"]);
        assert_eq!((asset.width, asset.height), (Some(8), Some(6)));
        assert!(asset.path.exists());
        assert_eq!(asset.kind, MediaKind::Image);
        let r = &srv.recorded()[0];
        assert_eq!(r.path, "/v1/images/generations");
        assert_eq!(r.header("authorization"), Some("Bearer sk-img"));
        let b = r.json();
        assert_eq!(b["background"], "transparent");
        assert_eq!(b["output_format"], "png");
        assert_eq!(b["model"], "gpt-image-1");
        assert_eq!(b["size"], "1536x1024");
    }

    #[test]
    fn rejects_png_without_alpha() {
        let png = png_bytes(false);
        let srv = MockServer::start(move |_, _| reply(&png));
        let dir = tempfile::tempdir().unwrap();
        let err = gen_for(&srv).generate("x", ImageSize::Square, dir.path()).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn needs_openai_key() {
        assert!(matches!(
            generate_transparent_image(&LlmConfig::default(), "x", ImageSize::Auto, Path::new(".")),
            Err(Error::NotConfigured(_))
        ));
    }

    #[test]
    fn svg_validation() {
        let ok = "Here:\n```svg\n<svg viewBox=\"0 0 10 10\"><circle cx=\"5\" cy=\"5\" r=\"4\" fill=\"red\"/></svg>\n```";
        let v = validate_svg(ok).unwrap();
        assert!(v.starts_with("<svg xmlns="));
        assert!(v.ends_with("</svg>"));
        assert!(validate_svg("<svg><script>alert(1)</script></svg>").is_err());
        assert!(validate_svg("<svg onload=\"x()\"></svg>").is_err());
        assert!(validate_svg("<svg><image href=\"http://x/y.png\"/></svg>").is_err());
        assert!(validate_svg("<svg style=\"background:#fff\"></svg>").is_err());
        assert!(validate_svg("no svg").is_err());
    }

    struct Fixed(&'static str);
    impl LlmClient for Fixed {
        fn complete(&self, _: &LlmRequest) -> Result<String> {
            Ok(self.0.into())
        }
    }

    #[test]
    fn svg_overlay_via_client() {
        let svg = generate_svg_overlay(
            &Fixed("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"></svg>"),
            "star",
        )
        .unwrap();
        assert!(svg.contains("viewBox"));
    }
}
