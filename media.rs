use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use reqwest::cookie::Jar;
use rodio::{Decoder, OutputStream, Sink, Source};

#[derive(Debug, Clone, Default)]
pub struct MediaTrackState {
    pub url: String,
    pub playing: bool,
    pub volume: f32,
    pub muted: bool,
    pub looped: bool,
    pub elapsed_secs: f32,
    pub started_at: Option<Instant>,
}

enum AudioCmd {
    Preload {
        url: String,
        cookie_jar: Option<Arc<Jar>>,
    },
    Play {
        key: String,
        url: String,
        cookie_jar: Option<Arc<Jar>>,
        volume: f32,
        looped: bool,
    },
    PlayBytes {
        key: String,
        url: String,
        bytes: Vec<u8>,
        volume: f32,
        looped: bool,
    },
    Pause {
        key: String,
    },
    StopAll,
    SetVolume {
        key: String,
        volume: f32,
    },
}

#[derive(Clone)]
pub struct MediaManager {
    tx: Sender<AudioCmd>,
    pub states: Arc<Mutex<HashMap<String, MediaTrackState>>>,
    pub last_error: Arc<Mutex<Option<String>>>,
}

impl Default for MediaManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaManager {
    pub fn shared() -> Self {
        static SHARED: std::sync::OnceLock<MediaManager> = std::sync::OnceLock::new();
        SHARED.get_or_init(MediaManager::new).clone()
    }

    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<AudioCmd>();
        let states: Arc<Mutex<HashMap<String, MediaTrackState>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let last_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let states_bg = Arc::clone(&states);
        let err_bg = Arc::clone(&last_error);
        let tx_bg = tx.clone();

        std::thread::spawn(move || {
            let Ok((_stream, stream_handle)) = OutputStream::try_default() else {
                if let Ok(mut le) = err_bg.lock() {
                    *le = Some("[Audio] OutputStream::try_default() failed".to_string());
                }
                while rx.recv().is_ok() {}
                return;
            };
            let mut sinks: HashMap<String, (String, Sink)> = HashMap::new();
            let mut bytes_cache: HashMap<String, Vec<u8>> = HashMap::new();

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    AudioCmd::Preload { url, cookie_jar } => {
                        if bytes_cache.contains_key(&url) {
                            continue;
                        }
                        let tx_dl = tx_bg.clone();
                        std::thread::spawn(move || {
                            if let Ok(bytes) = fetch_media_bytes(&url, cookie_jar) {
                                let _ = tx_dl.send(AudioCmd::PlayBytes {
                                    key: String::new(),
                                    url,
                                    bytes,
                                    volume: 0.0,
                                    looped: false,
                                });
                            }
                        });
                    }
                    AudioCmd::Play {
                        key,
                        url,
                        cookie_jar,
                        volume,
                        looped,
                    } => {
                        if let Some((_, old)) = sinks.remove(&key) {
                            old.stop();
                        }
                        if let Some(cached) = bytes_cache.get(&url) {
                            if let Ok(sink) = Sink::try_new(&stream_handle) {
                                if play_bytes_on_sink(&sink, cached, &url, volume, looped) {
                                    sinks.insert(key, (url, sink));
                                    continue;
                                }
                            }
                        }
                        let tx_dl = tx_bg.clone();
                        let states_dl = Arc::clone(&states_bg);
                        let err_dl = Arc::clone(&err_bg);
                        let key_dl = key.clone();
                        let url_dl = url.clone();
                        std::thread::spawn(move || {
                            match fetch_media_bytes(&url_dl, cookie_jar) {
                                Ok(bytes) => {
                                    let _ = tx_dl.send(AudioCmd::PlayBytes {
                                        key: key_dl,
                                        url: url_dl,
                                        bytes,
                                        volume,
                                        looped,
                                    });
                                }
                                Err(e) => {
                                    if let Ok(mut le) = err_dl.lock() {
                                        *le = Some(format!("[Audio] {}: {}", url_dl, e));
                                    }
                                    if let Ok(mut s) = states_dl.lock() {
                                        if let Some(st) = s.get_mut(&key_dl) {
                                            st.playing = false;
                                        }
                                    }
                                }
                            }
                        });
                    }
                    AudioCmd::PlayBytes {
                        key,
                        url,
                        bytes,
                        volume,
                        looped,
                    } => {
                        bytes_cache.insert(url.clone(), bytes.clone());
                        if key.is_empty() {
                            continue;
                        }
                        // Check if paused/stopped before bytes arrived
                        let still_playing = states_bg
                            .lock()
                            .ok()
                            .and_then(|s| s.get(&key).map(|st| st.playing))
                            .unwrap_or(true);
                        if !still_playing {
                            continue;
                        }
                        if let Some((_, old)) = sinks.remove(&key) {
                            old.stop();
                        }
                        if let Ok(sink) = Sink::try_new(&stream_handle) {
                            if play_bytes_on_sink(&sink, &bytes, &url, volume, looped) {
                                sinks.insert(key, (url, sink));
                            } else {
                                if let Ok(mut le) = err_bg.lock() {
                                    *le = Some(format!("[Audio] Failed to decode {}", url));
                                }
                                if let Ok(mut s) = states_bg.lock() {
                                    if let Some(st) = s.get_mut(&key) {
                                        st.playing = false;
                                    }
                                }
                            }
                        }
                    }
                    AudioCmd::Pause { key } => {
                        if let Some((_, sink)) = sinks.get(&key) {
                            sink.pause();
                        }
                    }
                    AudioCmd::StopAll => {
                        for (_, (_, sink)) in sinks.drain() {
                            sink.stop();
                        }
                    }
                    AudioCmd::SetVolume { key, volume } => {
                        if let Some((_, sink)) = sinks.get(&key) {
                            sink.set_volume(volume.clamp(0.0, 1.0));
                        }
                    }
                }
            }
        });

        Self { tx, states, last_error }
    }

    pub fn take_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|mut e| e.take())
    }

    pub fn preload(&self, url: &str, cookie_jar: Option<Arc<Jar>>) {
        if url.trim().is_empty() {
            return;
        }
        let _ = self.tx.send(AudioCmd::Preload {
            url: url.to_string(),
            cookie_jar,
        });
    }

    pub fn play(
        &self,
        key: &str,
        url: &str,
        cookie_jar: Option<Arc<Jar>>,
        volume: f32,
        looped: bool,
    ) {
        if let Ok(mut st) = self.states.lock() {
            let entry = st.entry(key.to_string()).or_default();
            if entry.url != url {
                entry.elapsed_secs = 0.0;
            }
            entry.url = url.to_string();
            entry.playing = true;
            entry.volume = volume.clamp(0.0, 1.0);
            entry.looped = looped;
            entry.started_at = Some(Instant::now());
        }
        let _ = self.tx.send(AudioCmd::Play {
            key: key.to_string(),
            url: url.to_string(),
            cookie_jar,
            volume,
            looped,
        });
    }

    pub fn pause(&self, key: &str) {
        if let Ok(mut st) = self.states.lock() {
            if let Some(entry) = st.get_mut(key) {
                if let Some(started) = entry.started_at.take() {
                    entry.elapsed_secs += started.elapsed().as_secs_f32();
                }
                entry.playing = false;
            }
        }
        let _ = self.tx.send(AudioCmd::Pause {
            key: key.to_string(),
        });
    }

    pub fn toggle(&self, key: &str, url: &str, cookie_jar: Option<Arc<Jar>>) -> bool {
        let is_playing = self.is_playing(key);
        if is_playing {
            self.pause(key);
            false
        } else {
            let vol = self
                .states
                .lock()
                .ok()
                .and_then(|s| s.get(key).map(|e| if e.muted { 0.0 } else { e.volume }))
                .unwrap_or(1.0);
            let looped = self
                .states
                .lock()
                .ok()
                .and_then(|s| s.get(key).map(|e| e.looped))
                .unwrap_or(false);
            self.play(key, url, cookie_jar, vol, looped);
            true
        }
    }

    pub fn stop_all(&self) {
        if let Ok(mut st) = self.states.lock() {
            st.clear();
        }
        let _ = self.tx.send(AudioCmd::StopAll);
    }

    pub fn set_volume(&self, key: &str, volume: f32, muted: bool) {
        let effective = if muted { 0.0 } else { volume.clamp(0.0, 1.0) };
        if let Ok(mut st) = self.states.lock() {
            let entry = st.entry(key.to_string()).or_default();
            entry.volume = volume.clamp(0.0, 1.0);
            entry.muted = muted;
        }
        let _ = self.tx.send(AudioCmd::SetVolume {
            key: key.to_string(),
            volume: effective,
        });
    }

    pub fn any_playing(&self) -> bool {
        self.states
            .lock()
            .ok()
            .map(|s| s.values().any(|e| e.playing))
            .unwrap_or(false)
    }

    pub fn is_playing(&self, key: &str) -> bool {
        self.states
            .lock()
            .ok()
            .and_then(|s| s.get(key).map(|e| e.playing))
            .unwrap_or(false)
    }

    pub fn current_time(&self, key: &str) -> f32 {
        self.states
            .lock()
            .ok()
            .and_then(|s| {
                s.get(key).map(|e| {
                    e.elapsed_secs
                        + e.started_at
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(0.0)
                })
            })
            .unwrap_or(0.0)
    }
}

fn play_bytes_on_sink(sink: &Sink, bytes: &[u8], url: &str, volume: f32, looped: bool) -> bool {
    let clean = strip_id3v2(bytes);
    if let Ok(source) = Decoder::new(Cursor::new(clean.to_vec()))
        .or_else(|_| Decoder::new_mp3(Cursor::new(clean.to_vec())))
        .or_else(|_| Decoder::new(Cursor::new(bytes.to_vec())))
    {
        sink.set_volume(volume.clamp(0.0, 1.0));
        if looped {
            sink.append(source.repeat_infinite());
        } else {
            sink.append(source);
        }
        sink.play();
        return true;
    }

    // Fallback: decode with Symphonia (with ID3v2 stripped and format fallbacks for .aac / .m4a / .opus)
    if let Some((samples, channels, sample_rate)) =
        decode_with_symphonia_hint(clean, url).or_else(|| decode_with_symphonia_hint(bytes, url))
    {
        let buf = rodio::buffer::SamplesBuffer::new(channels, sample_rate, samples);
        sink.set_volume(volume.clamp(0.0, 1.0));
        if looped {
            sink.append(buf.repeat_infinite());
        } else {
            sink.append(buf);
        }
        sink.play();
        return true;
    }
    false
}

fn decode_with_symphonia_hint(bytes: &[u8], url: &str) -> Option<(Vec<i16>, u16, u32)> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let path_part = url.split('?').next().unwrap_or(url);
    let url_ext = path_part
        .rsplit('.')
        .next()
        .filter(|ext| ext.len() <= 6 && !ext.contains('/'))
        .map(|s| s.to_lowercase());

    let mut exts: Vec<Option<String>> = Vec::new();
    if let Some(e) = url_ext {
        exts.push(Some(e));
    }
    exts.push(None);
    for fallback in ["m4a", "mp4", "aac", "mp3", "ogg"] {
        if !exts.iter().any(|x| x.as_deref() == Some(fallback)) {
            exts.push(Some(fallback.to_string()));
        }
    }

    let mut probed_opt = None;
    for ext in exts {
        let mut hint = Hint::new();
        if let Some(ref e) = ext {
            hint.with_extension(e);
        }
        let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
        if let Ok(probed) = symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        ) {
            probed_opt = Some(probed);
            break;
        }
    }
    let probed = probed_opt?;
    let mut format = probed.format;
    let track = format.default_track()?;
    let track_id = track.id;
    let channels = track.codec_params.channels.map(|c| c.count() as u16).unwrap_or(2);
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44100);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .ok()?;

    let mut out_samples: Vec<i16> = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        if let Ok(decoded) = decoder.decode(&packet) {
            let spec = *decoded.spec();
            let mut sbuf = SampleBuffer::<i16>::new(decoded.capacity() as u64, spec);
            sbuf.copy_interleaved_ref(decoded);
            out_samples.extend_from_slice(sbuf.samples());
        }
    }

    if out_samples.is_empty() {
        None
    } else {
        Some((out_samples, channels, sample_rate))
    }
}

fn strip_id3v2(bytes: &[u8]) -> &[u8] {
    if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let size = ((bytes[6] as usize & 0x7f) << 21)
            | ((bytes[7] as usize & 0x7f) << 14)
            | ((bytes[8] as usize & 0x7f) << 7)
            | (bytes[9] as usize & 0x7f);
        let offset = 10 + size;
        if offset < bytes.len() {
            return &bytes[offset..];
        }
    }
    bytes
}

fn fetch_media_bytes(url: &str, cookie_jar: Option<Arc<Jar>>) -> Result<Vec<u8>, String> {
    if let Some(rest) = url.strip_prefix("data:") {
        if let Some((meta, payload)) = rest.split_once(',') {
            if meta.contains(";base64") {
                return base64::engine::general_purpose::STANDARD
                    .decode(payload.trim())
                    .map_err(|e| format!("base64 error: {}", e));
            }
            return Ok(payload.as_bytes().to_vec());
        }
        return Err("invalid data URL".to_string());
    }
    if let Some(path) = url.strip_prefix("file:///") {
        return std::fs::read(path).map_err(|e| format!("file read error: {}", e));
    }
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36");
    if let Some(jar) = cookie_jar {
        builder = builder.cookie_provider(jar);
    }
    let client = builder.build().map_err(|e| format!("client build: {}", e))?;
    let referer = if url.contains(".cda.pl/") {
        "https://ebd.cda.pl/".to_string()
    } else {
        url::Url::parse(url)
            .ok()
            .map(|u| format!("{}://{}/", u.scheme(), u.host_str().unwrap_or("")))
            .unwrap_or_default()
    };
    let mut req = client.get(url).header("Accept", "*/*");
    if !referer.is_empty() {
        req = req.header("Referer", referer);
    }
    let resp = req.send().map_err(|e| format!("request failed: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let bytes = resp.bytes().map_err(|e| format!("body read: {}", e))?.to_vec();
    if bytes.starts_with(b"<!DOCTYPE") || bytes.starts_with(b"<html") {
        return Err("got HTML instead of audio (likely cookie/challenge block)".to_string());
    }
    Ok(bytes)
}
