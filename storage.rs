use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Dark,
    Midnight,
    Light,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::Dark
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchEngine {
    DuckDuckGo,
    Google,
    Bing,
    Brave,
}

impl Default for SearchEngine {
    fn default() -> Self {
        Self::DuckDuckGo
    }
}

impl SearchEngine {
    pub fn name(&self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Google => "Google",
            Self::Bing => "Bing",
            Self::Brave => "Brave Search",
        }
    }

    pub fn search_url(&self, query: &str) -> String {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        match self {
            Self::DuckDuckGo => format!("https://html.duckduckgo.com/html/?q={}", encoded),
            Self::Google => format!("https://www.google.com/search?q={}", encoded),
            Self::Bing => format!("https://www.bing.com/search?q={}", encoded),
            Self::Brave => format!("https://search.brave.com/search?q={}", encoded),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub theme: ThemeMode,
    pub search_engine: SearchEngine,
    pub homepage: String,
    pub adblock_enabled: bool,
    pub js_enabled: bool,
    pub show_bookmarks_bar: bool,
    pub default_zoom: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            search_engine: SearchEngine::DuckDuckGo,
            homepage: "velocity://newtab".to_string(),
            adblock_enabled: true,
            js_enabled: true,
            show_bookmarks_bar: true,
            default_zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub visited_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserData {
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
}

impl Default for BrowserData {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            bookmarks: vec![
                Bookmark {
                    title: "Start".to_string(),
                    url: "velocity://newtab".to_string(),
                    added_at: Utc::now(),
                },
                Bookmark {
                    title: "Showcase".to_string(),
                    url: "velocity://showcase".to_string(),
                    added_at: Utc::now(),
                },
                Bookmark {
                    title: "Wikipedia".to_string(),
                    url: "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
                    added_at: Utc::now(),
                },
                Bookmark {
                    title: "Example".to_string(),
                    url: "https://example.com".to_string(),
                    added_at: Utc::now(),
                },
                Bookmark {
                    title: "Hacker News".to_string(),
                    url: "https://news.ycombinator.com".to_string(),
                    added_at: Utc::now(),
                },
            ],
            history: Vec::new(),
        }
    }
}

pub struct Storage {
    data_path: PathBuf,
    pub data: BrowserData,
}

impl Storage {
    pub fn load() -> Self {
        let dir = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Velocity");
        let _ = fs::create_dir_all(&dir);
        let data_path = dir.join("browser_data.json");

        let data = if let Ok(raw) = fs::read_to_string(&data_path) {
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            let def = BrowserData::default();
            if let Ok(json) = serde_json::to_string_pretty(&def) {
                let _ = fs::write(&data_path, json);
            }
            def
        };

        Self { data_path, data }
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.data) {
            let _ = fs::write(&self.data_path, json);
        }
    }

    pub fn add_history(&mut self, title: &str, url: &str) {
        if url.starts_with("velocity://") || url.starts_with("data:") {
            return;
        }
        if let Some(last) = self.data.history.first() {
            if last.url == url {
                return;
            }
        }
        self.data.history.insert(
            0,
            HistoryEntry {
                title: if title.is_empty() {
                    url.to_string()
                } else {
                    title.to_string()
                },
                url: url.to_string(),
                visited_at: Utc::now(),
            },
        );
        if self.data.history.len() > 500 {
            self.data.history.truncate(500);
        }
        self.save();
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.data.bookmarks.iter().any(|b| b.url == url)
    }

    pub fn toggle_bookmark(&mut self, title: &str, url: &str) -> bool {
        if let Some(pos) = self.data.bookmarks.iter().position(|b| b.url == url) {
            self.data.bookmarks.remove(pos);
            self.save();
            false
        } else {
            self.data.bookmarks.push(Bookmark {
                title: if title.is_empty() {
                    url.to_string()
                } else {
                    title.to_string()
                },
                url: url.to_string(),
                added_at: Utc::now(),
            });
            self.save();
            true
        }
    }

    pub fn clear_history(&mut self) {
        self.data.history.clear();
        self.save();
    }
}
