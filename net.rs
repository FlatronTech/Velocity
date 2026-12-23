use base64::Engine as _;
use reqwest::blocking::Client;
use reqwest::cookie::Jar;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

use crate::storage::BrowserData;

#[derive(Debug, Clone)]
pub struct NetworkLogEntry {
    pub url: String,
    pub method: String,
    pub status: u16,
    pub content_type: String,
    pub size_bytes: usize,
    pub duration_ms: u64,
    pub blocked: bool,
}

#[derive(Debug, Clone)]
pub struct FetchResponse {
    pub final_url: String,
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

const ADBLOCK_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagmanager.com",
    "facebook.net",
    "connect.facebook.net",
    "ads.yahoo.com",
    "adnxs.com",
    "rubiconproject.com",
    "pubmatic.com",
    "criteo.com",
    "outbrain.com",
    "taboola.com",
    "scorecardresearch.com",
    "quantserve.com",
    "hotjar.com",
    "mixpanel.com",
    "amplitude.com",
    "segment.io",
    "sentry.io",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "amazon-adsystem.com",
];

#[derive(Clone)]
pub struct NetClient {
    client: Client,
    pub cookie_jar: Arc<Jar>,
    pub cache: HashMap<String, FetchResponse>,
    pub adblock_enabled: bool,
    pub blocked_count: usize,
}

impl NetClient {
    pub fn new(adblock_enabled: bool) -> Self {
        Self::with_jar(Arc::new(Jar::default()), adblock_enabled)
    }

    pub fn with_jar(cookie_jar: Arc<Jar>, adblock_enabled: bool) -> Self {
        let client = Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
            .timeout(Duration::from_secs(6))
            .redirect(reqwest::redirect::Policy::limited(10))
            .cookie_provider(Arc::clone(&cookie_jar))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            client,
            cookie_jar,
            cache: HashMap::new(),
            adblock_enabled,
            blocked_count: 0,
        }
    }

    pub fn set_cookie(&self, raw_url: &str, cookie_str: &str) {
        if let Ok(u) = Url::parse(raw_url) {
            self.cookie_jar.add_cookie_str(cookie_str, &u);
        }
    }

    pub fn fetch_post(&self, raw_url: &str, body: &str) -> Result<(u16, String), String> {
        let ct = if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') {
            "application/json"
        } else {
            "application/x-www-form-urlencoded"
        };
        let resp = self
            .client
            .post(raw_url)
            .header(reqwest::header::CONTENT_TYPE, ct)
            .body(body.to_string())
            .send()
            .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let text = resp.text().unwrap_or_default();
        Ok((status, text))
    }

    pub fn fetch_post_page(
        &mut self,
        raw_url: &str,
        body: &str,
        content_type: &str,
    ) -> (Result<FetchResponse, String>, NetworkLogEntry) {
        let start = Instant::now();
        if self.is_blocked(raw_url) {
            self.blocked_count += 1;
            let log = NetworkLogEntry {
                url: raw_url.to_string(),
                method: "POST".to_string(),
                status: 0,
                content_type: "blocked".to_string(),
                size_bytes: 0,
                duration_ms: 0,
                blocked: true,
            };
            return (Err("Blocked by built-in adblocker".to_string()), log);
        }
        match self
            .client
            .post(raw_url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body.to_string())
            .send()
        {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let final_url = resp.url().to_string();
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("text/html; charset=utf-8")
                    .to_string();
                match resp.bytes() {
                    Ok(bytes) => {
                        let res_body = bytes.to_vec();
                        let len = res_body.len();
                        let res = FetchResponse {
                            final_url,
                            status,
                            content_type: ct.clone(),
                            body: res_body,
                        };
                        let log = NetworkLogEntry {
                            url: raw_url.to_string(),
                            method: "POST".to_string(),
                            status,
                            content_type: ct.split(';').next().unwrap_or("").trim().to_string(),
                            size_bytes: len,
                            duration_ms: start.elapsed().as_millis() as u64,
                            blocked: false,
                        };
                        (Ok(res), log)
                    }
                    Err(e) => {
                        let log = NetworkLogEntry {
                            url: raw_url.to_string(),
                            method: "POST".to_string(),
                            status,
                            content_type: "error".to_string(),
                            size_bytes: 0,
                            duration_ms: start.elapsed().as_millis() as u64,
                            blocked: false,
                        };
                        (Err(e.to_string()), log)
                    }
                }
            }
            Err(e) => {
                let log = NetworkLogEntry {
                    url: raw_url.to_string(),
                    method: "POST".to_string(),
                    status: 0,
                    content_type: "error".to_string(),
                    size_bytes: 0,
                    duration_ms: start.elapsed().as_millis() as u64,
                    blocked: false,
                };
                (Err(e.to_string()), log)
            }
        }
    }

    pub fn is_blocked(&self, raw_url: &str) -> bool {
        if !self.adblock_enabled {
            return false;
        }
        if let Ok(parsed) = Url::parse(raw_url) {
            if let Some(host) = parsed.host_str() {
                let host_lower = host.to_lowercase();
                for &domain in ADBLOCK_DOMAINS {
                    if host_lower == domain || host_lower.ends_with(&format!(".{}", domain)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn fetch(&mut self, raw_url: &str, data: &BrowserData) -> (Result<FetchResponse, String>, NetworkLogEntry) {
        let start = Instant::now();

        if raw_url == "about:blank" {
            let resp = FetchResponse {
                final_url: "about:blank".to_string(),
                status: 200,
                content_type: "text/html; charset=utf-8".to_string(),
                body: b"<!DOCTYPE html><html><body style=\"background:#fff;\"></body></html>".to_vec(),
            };
            let log = NetworkLogEntry {
                url: "about:blank".to_string(),
                method: "GET".to_string(),
                status: 200,
                content_type: "text/html".to_string(),
                size_bytes: resp.body.len(),
                duration_ms: 0,
                blocked: false,
            };
            return (Ok(resp), log);
        }

        if raw_url.starts_with("velocity://") || raw_url.starts_with("cegla://") {
            let html = render_internal_page(raw_url, data);
            let bytes = html.into_bytes();
            let len = bytes.len();
            let resp = FetchResponse {
                final_url: raw_url.to_string(),
                status: 200,
                content_type: "text/html; charset=utf-8".to_string(),
                body: bytes,
            };
            let log = NetworkLogEntry {
                url: raw_url.to_string(),
                method: "GET".to_string(),
                status: 200,
                content_type: "text/html".to_string(),
                size_bytes: len,
                duration_ms: start.elapsed().as_millis() as u64,
                blocked: false,
            };
            return (Ok(resp), log);
        }

        if raw_url.starts_with("data:") {
            return match parse_data_url(raw_url) {
                Ok(resp) => {
                    let log = NetworkLogEntry {
                        url: if raw_url.len() > 80 {
                            format!("{}...", &raw_url[..80])
                        } else {
                            raw_url.to_string()
                        },
                        method: "DATA".to_string(),
                        status: 200,
                        content_type: resp.content_type.clone(),
                        size_bytes: resp.body.len(),
                        duration_ms: start.elapsed().as_millis() as u64,
                        blocked: false,
                    };
                    (Ok(resp), log)
                }
                Err(e) => {
                    let log = NetworkLogEntry {
                        url: raw_url.to_string(),
                        method: "DATA".to_string(),
                        status: 400,
                        content_type: "text/plain".to_string(),
                        size_bytes: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        blocked: false,
                    };
                    (Err(e), log)
                }
            };
        }

        if raw_url.starts_with("file://") {
            let path = raw_url.trim_start_matches("file:///").trim_start_matches("file://");
            let decoded = url::form_urlencoded::parse(path.as_bytes())
                .map(|(k, _)| k.to_string())
                .collect::<Vec<_>>()
                .join("");
            let file_path = if decoded.is_empty() { path.to_string() } else { path.replace("%20", " ") };
            return match std::fs::read(&file_path) {
                Ok(bytes) => {
                    let ct = guess_mime(&file_path);
                    let len = bytes.len();
                    let resp = FetchResponse {
                        final_url: raw_url.to_string(),
                        status: 200,
                        content_type: ct.clone(),
                        body: bytes,
                    };
                    let log = NetworkLogEntry {
                        url: raw_url.to_string(),
                        method: "FILE".to_string(),
                        status: 200,
                        content_type: ct,
                        size_bytes: len,
                        duration_ms: start.elapsed().as_millis() as u64,
                        blocked: false,
                    };
                    (Ok(resp), log)
                }
                Err(e) => {
                    let log = NetworkLogEntry {
                        url: raw_url.to_string(),
                        method: "FILE".to_string(),
                        status: 404,
                        content_type: "text/plain".to_string(),
                        size_bytes: 0,
                        duration_ms: start.elapsed().as_millis() as u64,
                        blocked: false,
                    };
                    (Err(format!("Cannot open file: {}", e)), log)
                }
            };
        }

        if self.is_blocked(raw_url) {
            self.blocked_count += 1;
            let log = NetworkLogEntry {
                url: raw_url.to_string(),
                method: "GET".to_string(),
                status: 0,
                content_type: "blocked".to_string(),
                size_bytes: 0,
                duration_ms: 0,
                blocked: true,
            };
            return (Err("Blocked by built-in adblocker".to_string()), log);
        }

        if let Some(cached) = self.cache.get(raw_url) {
            let log = NetworkLogEntry {
                url: raw_url.to_string(),
                method: "CACHE".to_string(),
                status: cached.status,
                content_type: cached.content_type.clone(),
                size_bytes: cached.body.len(),
                duration_ms: 0,
                blocked: false,
            };
            return (Ok(cached.clone()), log);
        }

        match self.client.get(raw_url).send() {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let final_url = resp.url().to_string();
                let content_type = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("application/octet-stream")
                    .to_string();
                match resp.bytes() {
                    Ok(bytes) => {
                        let body = bytes.to_vec();
                        let len = body.len();
                        let res = FetchResponse {
                            final_url,
                            status,
                            content_type: content_type.clone(),
                            body,
                        };
                        if status == 200 && len < 8 * 1024 * 1024 {
                            self.cache.insert(raw_url.to_string(), res.clone());
                        }
                        let log = NetworkLogEntry {
                            url: raw_url.to_string(),
                            method: "GET".to_string(),
                            status,
                            content_type: content_type.split(';').next().unwrap_or("").trim().to_string(),
                            size_bytes: len,
                            duration_ms: start.elapsed().as_millis() as u64,
                            blocked: false,
                        };
                        (Ok(res), log)
                    }
                    Err(e) => {
                        let log = NetworkLogEntry {
                            url: raw_url.to_string(),
                            method: "GET".to_string(),
                            status,
                            content_type: "error".to_string(),
                            size_bytes: 0,
                            duration_ms: start.elapsed().as_millis() as u64,
                            blocked: false,
                        };
                        (Err(format!("Error reading response: {}", e)), log)
                    }
                }
            }
            Err(e) => {
                let log = NetworkLogEntry {
                    url: raw_url.to_string(),
                    method: "GET".to_string(),
                    status: 0,
                    content_type: "network-error".to_string(),
                    size_bytes: 0,
                    duration_ms: start.elapsed().as_millis() as u64,
                    blocked: false,
                };
                (Err(format!("Network error: {}", e)), log)
            }
        }
    }
}

pub fn resolve_url(base: &str, relative: &str) -> String {
    let rel = relative.trim();
    if rel.is_empty() {
        return base.to_string();
    }
    if rel.starts_with("http://")
        || rel.starts_with("https://")
        || rel.starts_with("velocity://")
        || rel.starts_with("data:")
        || rel.starts_with("file://")
    {
        return rel.to_string();
    }
    if rel.starts_with("//") {
        if base.starts_with("http://") {
            return format!("http:{}", rel);
        }
        return format!("https:{}", rel);
    }
    if let Ok(base_url) = Url::parse(base) {
        if let Ok(joined) = base_url.join(rel) {
            return joined.to_string();
        }
    }
    rel.to_string()
}

pub fn normalize_input_url(input: &str, search_engine: crate::storage::SearchEngine) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "velocity://newtab".to_string();
    }
    if trimmed.starts_with("velocity://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("file://")
        || trimmed.starts_with("data:")
    {
        return trimmed.to_string();
    }
    if !trimmed.contains(' ') && (trimmed.contains('.') || trimmed.starts_with("localhost")) {
        if trimmed.starts_with("localhost") || trimmed.starts_with("127.0.0.1") {
            return format!("http://{}", trimmed);
        }
        return format!("https://{}", trimmed);
    }
    search_engine.search_url(trimmed)
}

fn parse_data_url(raw: &str) -> Result<FetchResponse, String> {
    let rest = raw.strip_prefix("data:").ok_or("Invalid data URL")?;
    let (meta, data) = rest.split_once(',').ok_or("Missing comma in data URL")?;
    let is_base64 = meta.ends_with(";base64") || meta == "base64";
    let content_type = meta
        .trim_end_matches(";base64")
        .trim_end_matches("base64")
        .to_string();
    let ct = if content_type.is_empty() {
        "text/plain;charset=utf-8".to_string()
    } else {
        content_type
    };
    let body = if is_base64 {
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|e| format!("Base64 error: {}", e))?
    } else {
        data.as_bytes().to_vec()
    };
    Ok(FetchResponse {
        final_url: raw.to_string(),
        status: 200,
        content_type: ct,
        body,
    })
}

fn guess_mime(path: &str) -> String {
    let lower = path.to_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        "text/html; charset=utf-8".to_string()
    } else if lower.ends_with(".css") {
        "text/css".to_string()
    } else if lower.ends_with(".js") {
        "application/javascript".to_string()
    } else if lower.ends_with(".svg") {
        "image/svg+xml".to_string()
    } else if lower.ends_with(".png") {
        "image/png".to_string()
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg".to_string()
    } else if lower.ends_with(".webp") {
        "image/webp".to_string()
    } else if lower.ends_with(".gif") {
        "image/gif".to_string()
    } else {
        "text/plain; charset=utf-8".to_string()
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_internal_page(url: &str, data: &BrowserData) -> String {
    match url {
        "velocity://showcase" | "cegla://showcase" => render_showcase_page(),
        "velocity://history" | "cegla://history" => render_history_page(data),
        "velocity://bookmarks" | "cegla://bookmarks" => render_bookmarks_page(data),
        "velocity://settings" | "cegla://settings" => render_settings_page(data),
        _ => render_newtab_page(data),
    }
}

fn render_newtab_page(data: &BrowserData) -> String {
    let mut tiles = String::new();
    for bm in data.bookmarks.iter().take(8) {
        let initial = bm.title.chars().next().unwrap_or('C').to_uppercase().to_string();
        tiles.push_str(&format!(
            r#"<a href="{url}" class="tile">
                <div class="tile-icon">{initial}</div>
                <div class="tile-title">{title}</div>
            </a>"#,
            url = escape_html(&bm.url),
            initial = escape_html(&initial),
            title = escape_html(&bm.title),
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="pl">
<head>
<meta charset="UTF-8">
<title>New Tab</title>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: 'Segoe UI', system-ui, sans-serif;
    background: linear-gradient(135deg, #0b0f19 0%, #131b2e 50%, #0d1322 100%);
    color: #e2e8f0;
    min-height: 100vh;
    padding: 48px 32px;
  }}
  .container {{
    max-width: 920px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 28px;
  }}
  .hero {{
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    margin-top: 24px;
  }}
  .badge {{
    background: linear-gradient(90deg, #f97316, #ef4444);
    color: #ffffff;
    font-size: 12px;
    font-weight: 700;
    padding: 5px 14px;
    border-radius: 999px;
    letter-spacing: 1px;
  }}
  h1 {{
    font-size: 44px;
    font-weight: 800;
    color: #ffffff;
    letter-spacing: -1px;
  }}
  .subtitle {{
    color: #94a3b8;
    font-size: 16px;
    text-align: center;
  }}
  .search-box {{
    width: 100%;
    max-width: 620px;
    display: flex;
    gap: 10px;
    background: #1e293b;
    border: 1px solid #334155;
    border-radius: 14px;
    padding: 8px 12px;
    box-shadow: 0 12px 32px rgba(0,0,0,0.35);
  }}
  .search-input {{
    flex: 1;
    background: transparent;
    border: none;
    color: #f8fafc;
    font-size: 15px;
    padding: 8px;
  }}
  .search-btn {{
    background: linear-gradient(135deg, #f97316, #ea580c);
    color: #ffffff;
    border: none;
    border-radius: 10px;
    padding: 10px 20px;
    font-weight: 600;
    font-size: 14px;
    cursor: pointer;
  }}
  .section-title {{
    width: 100%;
    font-size: 13px;
    font-weight: 700;
    color: #64748b;
    text-transform: uppercase;
    letter-spacing: 1.2px;
    margin-top: 8px;
  }}
  .grid {{
    width: 100%;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 16px;
  }}
  .tile {{
    background: #162032;
    border: 1px solid #263449;
    border-radius: 14px;
    padding: 20px 14px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    text-decoration: none;
    color: #e2e8f0;
  }}
  .tile:hover {{
    background: #1e2d45;
    border-color: #f97316;
  }}
  .tile-icon {{
    width: 44px;
    height: 44px;
    border-radius: 12px;
    background: linear-gradient(135deg, #f97316, #dc2626);
    color: #ffffff;
    font-size: 20px;
    font-weight: 800;
    display: flex;
    align-items: center;
    justify-content: center;
  }}
  .tile-title {{
    font-size: 14px;
    font-weight: 600;
    text-align: center;
  }}
  .cards {{
    width: 100%;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
    margin-top: 8px;
  }}
  .card {{
    background: #111827;
    border: 1px solid #1f2937;
    border-radius: 14px;
    padding: 18px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }}
  .card-title {{
    font-size: 15px;
    font-weight: 700;
    color: #f8fafc;
  }}
  .card-desc {{
    font-size: 13px;
    color: #94a3b8;
    line-height: 1.5;
  }}
</style>
</head>
<body>
  <div class="container">
    <div class="hero">
      <div class="badge">VELOCITY ENGINE 1.0 • PURE RUST</div>
      <h1>VelocityBrowser</h1>
      <p class="subtitle">Autorski silnik renderujący HTML5, CSS3 Flexbox/Grid, SVG, obrazy i JavaScript w czystym Rust.</p>
    </div>

    <form class="search-box" action="https://html.duckduckgo.com/html/" method="GET">
      <input class="search-input" type="text" name="q" placeholder="Wpisz adres URL lub zapytanie w wyszukiwarce..." />
      <button class="search-btn" type="submit">Szukaj</button>
    </form>

    <div class="section-title">Szybki dostęp</div>
    <div class="grid">
      {tiles}
    </div>

    <div class="section-title">Możliwości autorskiego silnika</div>
    <div class="cards">
      <div class="card">
        <div class="card-title">HTML5 + CSS3 Cascade</div>
        <div class="card-desc">Specyfikacyjny parser html5ever, kaskada selektorów, zmienne CSS var(), gradienty, cienie i zaokrąglenia.</div>
      </div>
      <div class="card">
        <div class="card-title">Flexbox &amp; CSS Grid</div>
        <div class="card-desc">Układ stron oparty na Taffy oraz kształtowanie tekstu Cosmic-Text z pełnym wsparciem polskich znaków.</div>
      </div>
      <div class="card">
        <div class="card-title">SVG, Media &amp; Boa JS</div>
        <div class="card-desc">Wektorowy rasteryzator tiny-skia, renderowanie SVG przez resvg, dekoder PNG/JPG/WebP/GIF oraz silnik JS Boa.</div>
      </div>
    </div>
  </div>
</body>
</html>"#,
        tiles = tiles
    )
}

fn render_showcase_page() -> String {
    r###"<!DOCTYPE html>
<html lang="pl">
<head>
<meta charset="UTF-8">
<title>VelocityEngine Showcase — Test Silnika</title>
<style>
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body {
    font-family: 'Segoe UI', system-ui, sans-serif;
    background: #0f172a;
    color: #e2e8f0;
    padding: 36px;
    line-height: 1.6;
  }
  .wrap { max-width: 980px; margin: 0 auto; display: flex; flex-direction: column; gap: 24px; }
  .header {
    background: linear-gradient(135deg, #1e293b, #0f172a);
    border: 1px solid #334155;
    border-radius: 16px;
    padding: 28px;
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  h1 { font-size: 30px; color: #ffffff; }
  .tag { background: #22c55e; color: #052e16; font-weight: 700; font-size: 12px; padding: 6px 12px; border-radius: 8px; }
  .grid-demo {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 16px;
  }
  .box {
    background: #1e293b;
    border: 1px solid #334155;
    border-radius: 12px;
    padding: 18px;
    box-shadow: 0 8px 20px rgba(0,0,0,0.25);
  }
  .box h3 { color: #f97316; margin-bottom: 8px; font-size: 16px; }
  .flex-row { display: flex; gap: 12px; align-items: center; flex-wrap: wrap; }
  .pill { background: #334155; color: #f8fafc; padding: 6px 12px; border-radius: 999px; font-size: 13px; }
  table { width: 100%; border-collapse: collapse; background: #1e293b; border-radius: 12px; overflow: hidden; }
  th, td { padding: 12px 16px; text-align: left; border-bottom: 1px solid #334155; }
  th { background: #0f172a; color: #94a3b8; font-size: 12px; text-transform: uppercase; }
  .btn {
    background: linear-gradient(90deg, #3b82f6, #6366f1);
    color: #ffffff;
    border: none;
    padding: 10px 18px;
    border-radius: 8px;
    font-weight: 600;
    cursor: pointer;
  }
  #js-output {
    background: #020617;
    border: 1px solid #1e293b;
    border-radius: 8px;
    padding: 12px;
    color: #38bdf8;
    font-family: monospace;
    font-size: 13px;
  }
</style>
</head>
<body>
  <div class="wrap">
    <div class="header">
      <div>
        <h1>VelocityEngine — Laboratorium Renderowania</h1>
        <p style="color:#94a3b8;">Weryfikacja CSS Grid, Flexbox, SVG, Tabel, Formularzy i JavaScript (Boa Engine)</p>
      </div>
      <div class="tag">SILNIK AKTYWNY</div>
    </div>

    <div class="grid-demo">
      <div class="box">
        <h3>1. Wektorowe SVG</h3>
        <svg width="140" height="60" viewBox="0 0 140 60">
          <rect x="2" y="2" width="136" height="56" rx="12" fill="#0f172a" stroke="#f97316" stroke-width="2"/>
          <circle cx="30" cy="30" r="16" fill="#f97316"/>
          <rect x="58" y="18" width="64" height="8" rx="4" fill="#38bdf8"/>
          <rect x="58" y="34" width="42" height="8" rx="4" fill="#94a3b8"/>
        </svg>
      </div>
      <div class="box">
        <h3>2. Flexbox &amp; Tagi</h3>
        <div class="flex-row">
          <span class="pill">HTML5</span>
          <span class="pill">CSS3</span>
          <span class="pill">Flexbox</span>
          <span class="pill">Grid</span>
          <span class="pill">Boa JS</span>
        </div>
      </div>
      <div class="box">
        <h3>3. JavaScript DOM</h3>
        <button class="btn" onclick="document.getElementById('js-output').textContent = 'Kliknięto! Silnik Boa JS działa poprawnie.';">Uruchom test JS</button>
        <div id="js-output" style="margin-top:10px;">Oczekiwanie na skrypt...</div>
      </div>
    </div>

    <div class="box">
      <h3>4. Tabela porównawcza komponentów silnika</h3>
      <table>
        <thead>
          <tr><th>Moduł</th><th>Technologia</th><th>Status</th></tr>
        </thead>
        <tbody>
          <tr><td>Parser HTML5</td><td>html5ever (WHATWG)</td><td>Pełne wsparcie</td></tr>
          <tr><td>Układ (Layout)</td><td>Taffy (Flexbox + Grid + Block)</td><td>Aktywny</td></tr>
          <tr><td>Tekst i czcionki</td><td>cosmic-text + swash</td><td>Antyaliasing + UTF-8</td></tr>
          <tr><td>Rasteryzacja 2D &amp; SVG</td><td>tiny-skia + resvg</td><td>Aktywny</td></tr>
          <tr><td>JavaScript</td><td>Boa Engine (ECMAScript)</td><td>Aktywny</td></tr>
        </tbody>
      </table>
    </div>
  </div>
  <script>
    console.log("VelocityEngine Showcase załadowany pomyślnie!");
  </script>
</body>
</html>"###.to_string()
}

fn render_history_page(data: &BrowserData) -> String {
    let mut rows = String::new();
    for item in &data.history {
        rows.push_str(&format!(
            r#"<div class="row">
                <a class="link" href="{url}">{title}</a>
                <span class="url">{url}</span>
                <span class="time">{time}</span>
            </div>"#,
            url = escape_html(&item.url),
            title = escape_html(&item.title),
            time = item.visited_at.format("%Y-%m-%d %H:%M"),
        ));
    }
    if rows.is_empty() {
        rows = r#"<p style="color:#64748b;">Historia przeglądania jest pusta.</p>"#.to_string();
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="pl">
<head><meta charset="UTF-8"><title>History</title>
<style>
  body {{ font-family: 'Segoe UI', sans-serif; background: #0b0f19; color: #e2e8f0; padding: 36px; }}
  .wrap {{ max-width: 880px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }}
  h1 {{ font-size: 28px; color: #fff; margin-bottom: 8px; }}
  .row {{ background: #162032; border: 1px solid #263449; border-radius: 10px; padding: 14px 18px; display: flex; flex-direction: column; gap: 4px; }}
  .link {{ color: #38bdf8; font-weight: 600; font-size: 15px; text-decoration: none; }}
  .url {{ color: #64748b; font-size: 12px; }}
  .time {{ color: #94a3b8; font-size: 12px; }}
</style></head>
<body><div class="wrap"><h1>Historia przeglądania</h1>{rows}</div></body></html>"#,
        rows = rows
    )
}

fn render_bookmarks_page(data: &BrowserData) -> String {
    let mut rows = String::new();
    for item in &data.bookmarks {
        rows.push_str(&format!(
            r#"<a class="card" href="{url}">
                <div class="title">{title}</div>
                <div class="url">{url}</div>
            </a>"#,
            url = escape_html(&item.url),
            title = escape_html(&item.title),
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="pl">
<head><meta charset="UTF-8"><title>Bookmarks</title>
<style>
  body {{ font-family: 'Segoe UI', sans-serif; background: #0b0f19; color: #e2e8f0; padding: 36px; }}
  .wrap {{ max-width: 880px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }}
  h1 {{ font-size: 28px; color: #fff; }}
  .grid {{ display: grid; grid-template-columns: repeat(2, 1fr); gap: 14px; }}
  .card {{ background: #162032; border: 1px solid #263449; border-radius: 12px; padding: 16px; text-decoration: none; display: flex; flex-direction: column; gap: 6px; }}
  .title {{ color: #f8fafc; font-weight: 700; font-size: 16px; }}
  .url {{ color: #38bdf8; font-size: 13px; }}
</style></head>
<body><div class="wrap"><h1>Zakładki</h1><div class="grid">{rows}</div></div></body></html>"#,
        rows = rows
    )
}

fn render_settings_page(data: &BrowserData) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="pl">
<head><meta charset="UTF-8"><title>Ustawienia — Velocity</title>
<style>
  body {{ font-family: 'Segoe UI', sans-serif; background: #0b0f19; color: #e2e8f0; padding: 36px; }}
  .wrap {{ max-width: 780px; margin: 0 auto; display: flex; flex-direction: column; gap: 16px; }}
  h1 {{ font-size: 28px; color: #fff; }}
  .card {{ background: #162032; border: 1px solid #263449; border-radius: 12px; padding: 20px; display: flex; flex-direction: column; gap: 10px; }}
  .kv {{ display: flex; justify-content: space-between; border-bottom: 1px solid #263449; padding-bottom: 8px; }}
  .k {{ color: #94a3b8; }}
  .v {{ color: #f8fafc; font-weight: 600; }}
</style></head>
<body><div class="wrap">
  <h1>Ustawienia Velocity</h1>
  <div class="card">
    <div class="kv"><span class="k">Wyszukiwarka domyślna</span><span class="v">{engine}</span></div>
    <div class="kv"><span class="k">Strona główna</span><span class="v">{home}</span></div>
    <div class="kv"><span class="k">VelocityShield AdBlocker</span><span class="v">{adblock}</span></div>
    <div class="kv"><span class="k">Silnik JavaScript (Boa)</span><span class="v">{js}</span></div>
    <div class="kv"><span class="k">Domyślne powiększenie</span><span class="v">{zoom}%</span></div>
  </div>
  <p style="color:#64748b; font-size:13px;">Użyj panelu menu w prawym górnym rogu paska narzędzi, aby zmieniać motyw, wyszukiwarkę, AdBlocker i JS w locie.</p>
</div></body></html>"#,
        engine = data.settings.search_engine.name(),
        home = escape_html(&data.settings.homepage),
        adblock = if data.settings.adblock_enabled { "Włączony" } else { "Wyłączony" },
        js = if data.settings.js_enabled { "Włączony" } else { "Wyłączony" },
        zoom = (data.settings.default_zoom * 100.0).round() as i32
    )
}
