//! Search YouTube Music and prepare audio for Waveamp's native playback engine.

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct YtSong {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration: String,
}

pub fn watch_url(video_id: &str) -> String {
    format!("https://music.youtube.com/watch?v={video_id}")
}

fn valid_video_id(value: &str) -> bool {
    value.len() == 11
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub fn song_from_link(value: &str) -> Option<YtSong> {
    let url = url::Url::parse(value.trim()).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let id = match url.host_str()? {
        "youtu.be" => url.path().trim_start_matches('/').to_owned(),
        "music.youtube.com" | "www.youtube.com" | "youtube.com" if url.path() == "/watch" => url
            .query_pairs()
            .find(|(key, _)| key == "v")?
            .1
            .into_owned(),
        _ => return None,
    };
    valid_video_id(&id).then(|| YtSong {
        video_id: id,
        title: "YouTube Music track".to_owned(),
        artist: String::new(),
        duration: String::new(),
    })
}

/// Search the public web endpoint on a worker thread.
pub fn spawn_search(query: String, tx: std::sync::mpsc::Sender<Result<Vec<YtSong>, String>>) {
    std::thread::spawn(move || {
        let _ = tx.send(search(&query));
    });
}

fn search(query: &str) -> Result<Vec<YtSong>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let url = "https://music.youtube.com/youtubei/v1/search?alt=json";
    let today = time::OffsetDateTime::now_utc()
        .date()
        .to_string()
        .replace('-', "");
    let body = serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": format!("1.{today}.01.00"),
                "hl": "en"
            },
            "user": {}
        },
        "query": query,
        "params": "EgWKAQIIAWoMEA4QChADEAQQCRAF"
    });

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .build();
    let response = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Origin", "https://music.youtube.com")
        .set("Referer", "https://music.youtube.com/")
        .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) Waveamp/0.1")
        .send_string(&body.to_string())
        .map_err(|err| match err {
            ureq::Error::Status(code, _) => format!("YouTube Music answered with error {code}"),
            _ => "Could not reach YouTube Music".to_owned(),
        })?;

    let body_text = response
        .into_string()
        .map_err(|err| format!("YouTube Music sent an unexpected answer: {err}"))?;
    let value: serde_json::Value = serde_json::from_str(&body_text)
        .map_err(|err| format!("YouTube Music sent an unexpected answer: {err}"))?;

    if let Some(error) = value.get("error") {
        return Err(format!("YouTube Music refused the search: {error}"));
    }

    let mut songs = Vec::new();
    collect_songs(&value, &mut songs);
    dedupe(&mut songs);
    if songs.is_empty() {
        return Err("No songs were found for that search".to_owned());
    }
    Ok(songs)
}

fn collect_songs(value: &serde_json::Value, out: &mut Vec<YtSong>) {
    if out.len() >= 20 {
        return;
    }
    match value {
        serde_json::Value::Object(map) => {
            if let Some(row) = map.get("musicResponsiveListItemRenderer") {
                if let Some(song) = parse_row(row) {
                    out.push(song);
                }
            }
            for child in map.values() {
                collect_songs(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                collect_songs(child, out);
            }
        }
        _ => {}
    }
}

fn parse_row(row: &serde_json::Value) -> Option<YtSong> {
    let video_id = find_key(row, "videoId")?.as_str()?;
    if !valid_video_id(video_id) {
        return None;
    }
    let columns = row.get("flexColumns")?.as_array()?;

    let mut texts: Vec<String> = Vec::new();
    for column in columns {
        let runs = column
            .get("musicResponsiveListItemFlexColumnRenderer")
            .and_then(|c| c.get("text"))
            .and_then(|t| t.get("runs"))
            .and_then(|r| r.as_array());
        if let Some(runs) = runs {
            for run in runs {
                if let Some(text) = run.get("text").and_then(|t| t.as_str()) {
                    let text = text.trim();
                    if !text.is_empty() {
                        texts.push(text.to_owned());
                    }
                }
            }
        }
    }

    if texts.is_empty() {
        return None;
    }
    let title = texts[0].clone();
    let mut artist = "YouTube Music".to_owned();
    let mut duration = String::new();
    for text in texts.iter().skip(1) {
        if looks_like_time(text) && duration.is_empty() {
            duration = text.clone();
        } else if text != "\u{2022}" && !text.contains(" views") && artist == "YouTube Music" {
            artist = text.clone();
        }
    }
    Some(YtSong {
        video_id: video_id.to_owned(),
        title,
        artist,
        duration,
    })
}

fn looks_like_time(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    (parts.len() == 2 || parts.len() == 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn find_key<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(found) = map.get(key) {
                if !found.is_null() {
                    return Some(found);
                }
            }
            for child in map.values() {
                if let Some(found) = find_key(child, key) {
                    return Some(found);
                }
            }
            None
        }
        serde_json::Value::Array(items) => {
            for child in items {
                if let Some(found) = find_key(child, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn dedupe(songs: &mut Vec<YtSong>) {
    let mut seen = std::collections::HashSet::new();
    songs.retain(|song| seen.insert(song.video_id.clone()));
}

pub type AudioBytes = Arc<[u8]>;

pub struct AudioRequest {
    pub result: mpsc::Receiver<Result<AudioBytes, String>>,
    cancelled: Arc<AtomicBool>,
    pub play_when_ready: bool,
}

impl AudioRequest {
    pub fn start(video_id: String) -> Self {
        let (sender, result) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        std::thread::spawn(move || {
            let _ = sender.send(load_audio(&video_id, &worker_cancelled));
        });
        Self {
            result,
            cancelled,
            play_when_ready: true,
        }
    }
}

impl Drop for AudioRequest {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn helper_executable() -> PathBuf {
    let name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    if let Ok(executable) = std::env::current_exe() {
        let beside_app = executable.with_file_name(name);
        if beside_app.is_file() {
            return beside_app;
        }
    }
    #[cfg(target_os = "macos")]
    for parent in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let path = PathBuf::from(parent).join(name);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from(name)
}

fn load_audio(video_id: &str, cancelled: &AtomicBool) -> Result<AudioBytes, String> {
    if !valid_video_id(video_id) || cancelled.load(Ordering::Relaxed) {
        return Err("Could not open that YouTube Music track".to_owned());
    }
    let mut command = Command::new(helper_executable());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.args([
        "--ignore-config",
        "--quiet",
        "--no-warnings",
        "--no-playlist",
        "--no-cache-dir",
        "--socket-timeout",
        "10",
        "--retries",
        "1",
        "--fragment-retries",
        "1",
        "--max-filesize",
        "48M",
        "-f",
        "bestaudio[ext=m4a]/best[ext=mp4][acodec^=mp4a][height<=360]",
        "-o",
        "-",
        "--",
        &watch_url(video_id),
    ]);
    read_helper_output(command, cancelled)
}

fn read_helper_output(mut command: Command, cancelled: &AtomicBool) -> Result<AudioBytes, String> {
    const AUDIO_LIMIT: u64 = 48 * 1024 * 1024;
    let temp_error = |err| format!("Could not buffer the online track: {err}");
    let mut audio = tempfile::tempfile().map_err(temp_error)?;
    let mut errors = tempfile::tempfile().map_err(temp_error)?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(audio.try_clone().map_err(temp_error)?)
        .stderr(errors.try_clone().map_err(temp_error)?)
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                "YouTube Music playback requires the yt-dlp helper.".to_owned()
            } else {
                format!("Could not start yt-dlp: {err}")
            }
        })?;

    let started = Instant::now();
    let status = loop {
        let timeout = started.elapsed() >= Duration::from_secs(60);
        let over_limit = audio.metadata().is_ok_and(|info| info.len() > AUDIO_LIMIT);
        if timeout || over_limit || cancelled.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if over_limit {
                "This track is too large to buffer"
            } else if timeout {
                "YouTube Music took too long to send the audio"
            } else {
                "YouTube Music playback was cancelled"
            }
            .to_owned());
        }

        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(60)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not read the yt-dlp result: {err}"));
            }
        }
    };

    if !status.success() {
        let mut log = String::new();
        let _ = errors.seek(SeekFrom::Start(0));
        let _ = errors.take(8192).read_to_string(&mut log);
        return Err(
            if log.contains("Unable to download") || log.contains("Failed to resolve") {
                "Could not reach YouTube Music"
            } else if log.contains("Sign in") || log.contains("login") {
                "YouTube Music requires sign-in for this track"
            } else {
                "YouTube Music could not play this track. Try another song or update yt-dlp."
            }
            .to_owned(),
        );
    }

    audio.seek(SeekFrom::Start(0)).map_err(temp_error)?;
    let mut bytes = Vec::new();
    audio
        .take(AUDIO_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(temp_error)?;
    if bytes.is_empty() || bytes.len() as u64 > AUDIO_LIMIT {
        return Err("YouTube Music did not send playable audio for this track".to_owned());
    }
    Ok(bytes.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_and_links_a_song_without_an_account() {
        let row = json!({
            "playlistItemData": { "videoId": "abcdefghijk" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": {"runs": [
                    {"text": "First Light"}
                ]} } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": {"runs": [
                    {"text": "Paper Planets"}, {"text": " • "}, {"text": "3:15"}
                ]} } }
            ]
        });
        let song = parse_row(&row).expect("song metadata");
        assert_eq!(song.title, "First Light");
        assert_eq!(song.artist, "Paper Planets");
        assert_eq!(song.duration, "3:15");
        assert_eq!(
            watch_url(&song.video_id),
            "https://music.youtube.com/watch?v=abcdefghijk"
        );
        let linked = song_from_link("https://music.youtube.com/watch?v=abcdefghijk&list=abc")
            .expect("YouTube Music link");
        assert_eq!(linked.video_id, "abcdefghijk");
        assert!(song_from_link("https://example.com/watch?v=abcdefghijk").is_none());
    }
}
