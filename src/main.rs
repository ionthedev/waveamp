#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Waveamp: a classic three-part music player for Windows, macOS and Linux.
//!
//! The whole skin is drawn from simple shapes (no images from any player), the
//! sound comes from rodio with a hand-made ten band equalizer, and the optional
//! YouTube Music panel prepares audio for the same native playback engine.

mod audio;
mod font;
mod library;
mod paint;
mod ytmusic;

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use audio::{AudioEngine, EqShared};
use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind,
    Vec2,
};
use library::MUSIC_TYPES;
use paint::*;
use ytmusic::{AudioBytes, AudioRequest, YtSong};

// ---------------------------------------------------------------------------
// Classic geometry, in the 267 pixel wide units of the old skin
// ---------------------------------------------------------------------------

const BW: f32 = 267.0;
const MAIN_H: f32 = 115.0;
const EQ_H: f32 = 115.0;
const PL_H: f32 = 190.0;
const YT_H: f32 = 176.0;
const GAP: f32 = 2.0;
const LIBRARY_H: f32 = 148.0;
const PLAYLIST_CHROME: f32 = 56.0;
const PLAYLIST_MIN: f32 = 60.0;
const PLAYLIST_ROW: f32 = 17.0;
const DEFAULT_HEIGHT: f32 = MAIN_H + EQ_H + PL_H + 2.0 * GAP;
const STARTUP_WIDTH: f32 = 432.0;
const STARTUP_SIZE: Vec2 = Vec2::new(STARTUP_WIDTH, DEFAULT_HEIGHT * STARTUP_WIDTH / BW);
const MIN_PLAYER_SIZE: Vec2 = Vec2::new(BW * 0.85, MAIN_H * 1.25);

const BAND_LABEL: [&str; 10] = [
    "60", "170", "310", "600", "1K", "3K", "6K", "12K", "14K", "16K",
];
const BAND_X: [f32; 10] = [
    81.0, 98.5, 116.0, 133.5, 151.0, 168.5, 186.0, 203.5, 221.0, 238.5,
];

const PRESET_NAMES: [&str; 6] = ["Flat", "Rock", "Pop", "Bass", "Vocal", "Techno"];
const PRESETS: [[f32; 10]; 6] = [
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [5.0, 3.0, -1.0, -2.0, 0.0, 2.0, 4.0, 5.0, 5.0, 5.0],
    [-1.0, 2.0, 4.0, 5.0, 3.0, 0.0, -1.0, -1.0, 1.0, 2.0],
    [7.0, 5.0, 2.0, 0.0, -1.0, -2.0, -3.0, -3.0, -2.0, -1.0],
    [-2.0, -1.0, 0.0, 2.0, 4.0, 5.0, 4.0, 2.0, 0.0, -1.0],
    [4.0, 3.0, 1.0, 0.0, 0.0, -1.0, 1.0, 3.0, 4.0, 4.0],
];

const IDLE_HINT: &str = "ADD opens your music files";
const RED: Color32 = Color32::from_rgb(232, 82, 68);

// ---------------------------------------------------------------------------
// Playlist model
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Track {
    title: String,
    artist: String,
    album: String,
    demo: bool,
    path: Option<PathBuf>,
    video_id: Option<String>,
    length: f64,
}

impl Track {
    fn demo() -> Self {
        Self {
            title: "First Light".to_owned(),
            artist: "Waveamp Demo".to_owned(),
            album: "Demo Sessions".to_owned(),
            demo: true,
            path: None,
            video_id: None,
            length: audio::DEMO_LENGTH,
        }
    }

    fn from_path(path: PathBuf) -> Self {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        let cleaned = stem.replace('_', " ");
        let (artist, title) = match cleaned.split_once(" - ") {
            Some((a, t)) => (a.trim().to_owned(), t.trim().to_owned()),
            None => ("Local file".to_owned(), cleaned.trim().to_owned()),
        };
        let tags = library::read_tags(&path, false);
        Self {
            title: tags.title.unwrap_or(title),
            artist: tags.artist.unwrap_or(artist),
            album: tags.album.unwrap_or_default(),
            demo: false,
            path: Some(path),
            video_id: None,
            length: 0.0,
        }
    }

    fn from_youtube(song: &YtSong) -> Self {
        let seconds = parse_time(&song.duration);
        Self {
            title: song.title.clone(),
            album: String::new(),
            demo: false,
            artist: song.artist.clone(),
            path: None,
            video_id: Some(song.video_id.clone()),
            length: seconds,
        }
    }

    fn line(&self, number: usize) -> String {
        let label = if self.artist.trim().is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        };
        format!("{number}. {label}")
    }
}

fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".to_owned();
    }
    let total = secs.round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn fmt_long(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "--:--".to_owned();
    }
    fmt_time(secs)
}

fn parse_time(text: &str) -> f64 {
    let mut total = 0.0;
    for part in text.split(':') {
        if let Ok(value) = part.trim().parse::<f64>() {
            total = total * 60.0 + value;
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Screenshot support
// ---------------------------------------------------------------------------

struct Shot {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

fn launch_paths() -> (Option<PathBuf>, Vec<PathBuf>) {
    let mut args = std::env::args_os().skip(1);
    let mut screenshot = None;
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--screenshot" {
            screenshot = args.next().map(PathBuf::from);
        } else if let Some(path) = arg
            .to_str()
            .and_then(|arg| arg.strip_prefix("--screenshot="))
        {
            screenshot = Some(PathBuf::from(path));
        } else {
            files.push(PathBuf::from(arg));
        }
    }
    (screenshot, files)
}

fn save_png(path: &Path, image: &egui::ColorImage) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create the screenshot folder: {e}"))?;
        }
    }
    let width = image.size[0] as u32;
    let height = image.size[1] as u32;
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for pixel in &image.pixels {
        let [r, g, b, a] = pixel.to_array();
        bytes.extend_from_slice(&[r, g, b, a]);
    }
    image::save_buffer(path, &bytes, width, height, image::ColorType::Rgba8)
        .map_err(|e| format!("Could not save the screenshot: {e}"))
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

struct WaveApp {
    #[cfg(target_os = "linux")]
    startup_size_frames: u8,
    tracks: Vec<Track>,
    selected: usize,
    current: Option<usize>,
    playing: bool,
    position: f64,
    volume: f32,
    balance: f32,
    repeat: bool,
    shuffle: bool,
    eq_on: bool,
    gains: [f32; 10],
    preamp: f32,
    preset: usize,
    presets_open: bool,
    show_eq: bool,
    show_pl: bool,
    show_yt: bool,
    yt_enabled: bool,
    yt_query: String,
    yt_results: Vec<YtSong>,
    yt_selected: usize,
    yt_scroll: f32,
    yt_searching: bool,
    yt_error: Option<String>,
    yt_rx: Option<Receiver<Result<Vec<YtSong>, String>>>,
    online_request: Option<AudioRequest>,
    online_audio: Option<(String, AudioBytes)>,
    status: Option<(String, Instant)>,
    scroll: f32,
    playlist_view_height: f32,
    reveal_panel: Option<OptionalPanel>,
    levels: [f32; 24],
    peaks: [f32; 24],
    phase: f32,
    rng: u64,
    last_tick: Instant,
    audio: AudioEngine,
    eq: Arc<EqShared>,
    shot: Option<Shot>,
    show_library: bool,
    library_query: String,
    cover_path: Option<PathBuf>,
    cover: Option<egui::TextureHandle>,
    audio_info: Option<(u32, u16, Option<u64>)>,
    last_track_change: f32,
}

impl WaveApp {
    fn new(ctx: &egui::Context, shot_path: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = OUTER;
        visuals.panel_fill = OUTER;
        visuals.override_text_color = Some(TEXT);
        ctx.set_visuals(visuals);
        ctx.style_mut(|style| {
            style.spacing.item_spacing = Vec2::new(4.0, 4.0);
            style.spacing.button_padding = Vec2::new(6.0, 3.0);
        });

        let mut app = Self {
            #[cfg(target_os = "linux")]
            startup_size_frames: 3,
            tracks: vec![Track::demo()],
            selected: 0,
            current: None,
            playing: false,
            position: 0.0,
            volume: 0.62,
            balance: 0.0,
            repeat: false,
            shuffle: false,
            eq_on: true,
            gains: [0.0; 10],
            preamp: 0.0,
            preset: 0,
            presets_open: false,
            show_eq: true,
            show_pl: true,
            show_yt: false,
            yt_enabled: false,
            yt_query: String::new(),
            yt_results: Vec::new(),
            yt_selected: 0,
            yt_scroll: 0.0,
            yt_searching: false,
            yt_error: None,
            yt_rx: None,
            online_request: None,
            online_audio: None,
            status: None,
            scroll: 0.0,
            playlist_view_height: PL_H - PLAYLIST_CHROME,
            reveal_panel: None,
            levels: [0.0; 24],
            peaks: [0.0; 24],
            phase: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
            last_tick: Instant::now(),
            audio: AudioEngine::new(),
            eq: Arc::new(EqShared::new()),
            shot: shot_path.map(|path| Shot {
                path,
                frames: 0,
                requested: false,
            }),
            show_library: false,
            library_query: String::new(),
            cover_path: None,
            cover: None,
            audio_info: None,
            last_track_change: 0.0,
        };
        app.apply_eq();
        app.audio.set_volume(app.volume);
        app
    }

    fn apply_eq(&self) {
        self.eq.set_enabled(self.eq_on);
        self.eq.set_preamp(self.preamp);
        self.eq.set_balance(self.balance);
        for band in 0..10 {
            self.eq.set_gain(band, self.gains[band]);
        }
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), Instant::now()));
    }

    fn status_text(&self) -> Option<&str> {
        self.status.as_ref().and_then(|(text, at)| {
            if at.elapsed() < Duration::from_secs(7) {
                Some(text.as_str())
            } else {
                None
            }
        })
    }

    fn total_length(&self) -> f64 {
        self.tracks.iter().map(|t| t.length).sum()
    }

    fn current_length(&self) -> f64 {
        self.current
            .and_then(|i| self.tracks.get(i))
            .map(|t| t.length)
            .unwrap_or(0.0)
    }

    fn play_index(&mut self, index: usize) {
        let Some(track) = self.tracks.get(index) else {
            return;
        };
        let video_id = track.video_id.clone();
        self.selected = index;
        self.current = Some(index);
        self.position = 0.0;
        self.last_track_change = self.phase;
        self.audio_info = None;
        self.scroll_to(index);
        self.stop();
        self.yt_error = None;
        self.status = None;
        if let Some(id) = video_id {
            if !self.yt_enabled {
                self.show_yt = true;
                self.reveal_panel = Some(OptionalPanel::YouTube);
                self.set_status("Enable YouTube Music to play this track");
                return;
            }
            if self
                .online_audio
                .as_ref()
                .is_some_and(|(cached, _)| cached == &id)
            {
                self.load_current(0.0, true);
            } else {
                self.online_audio = None;
                self.online_request = Some(AudioRequest::start(id));
            }
        } else {
            self.online_audio = None;
            self.load_current(0.0, true);
        }
    }

    fn poll_online_audio(&mut self) {
        let Some(request) = &self.online_request else {
            return;
        };
        let result = match request.result.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("YouTube Music loading stopped".to_owned())
            }
            Ok(result) => result,
        };
        let playing = request.play_when_ready;
        self.online_request = None;
        match result {
            Ok(bytes) => {
                if let Some(id) = self
                    .current
                    .and_then(|index| self.tracks.get(index))
                    .and_then(|track| track.video_id.clone())
                {
                    self.online_audio = Some((id, bytes));
                    self.load_current(0.0, playing);
                }
            }
            Err(err) => {
                self.yt_error = Some(err.clone());
                self.set_status(err);
            }
        }
    }

    fn load_current(&mut self, position: f64, playing: bool) -> bool {
        let Some(index) = self.current else {
            return false;
        };
        let Some(track) = self.tracks.get_mut(index) else {
            return false;
        };
        let (result, bytes) = if track.demo {
            (
                self.audio.load_demo(position, playing, self.eq.clone()),
                Some(audio::DEMO.len() as u64),
            )
        } else if let Some(path) = &track.path {
            let length = std::fs::metadata(path).ok().map(|metadata| metadata.len());
            (
                self.audio.load(path, position, playing, self.eq.clone()),
                length,
            )
        } else if let Some((id, bytes)) = &self.online_audio {
            if track.video_id.as_ref() != Some(id) {
                return false;
            }
            (
                self.audio
                    .load_online(bytes.clone(), position, playing, self.eq.clone()),
                Some(bytes.len() as u64),
            )
        } else {
            return false;
        };

        match result {
            Ok(info) => {
                if info.duration > 0.0 {
                    track.length = info.duration;
                }
                let kbps = bytes
                    .filter(|_| track.length > 0.0)
                    .map(|bytes| (bytes as f64 * 8.0 / track.length / 1000.0).round() as u64);
                self.audio_info = Some((info.rate, info.channels, kbps));
                self.position = position;
                self.playing = playing;
                self.status = None;
                true
            }
            Err(err) => {
                self.set_status(err);
                false
            }
        }
    }

    fn play(&mut self) {
        if self.tracks.is_empty() {
            self.add_files_dialog();
            return;
        }
        if self.current == Some(self.selected) {
            if let Some(request) = &mut self.online_request {
                request.play_when_ready = true;
                return;
            }
        }
        if self.current != Some(self.selected)
            || self.audio.position().is_none()
            || self.audio.ended()
        {
            self.play_index(self.selected);
        } else {
            self.playing = true;
            self.audio.set_playing(true);
        }
    }

    fn pause(&mut self) {
        if let Some(request) = &mut self.online_request {
            request.play_when_ready = false;
        }
        self.playing = false;
        self.audio.set_playing(false);
    }

    fn toggle_play(&mut self) {
        if self.playing
            || self
                .online_request
                .as_ref()
                .is_some_and(|request| request.play_when_ready)
        {
            self.pause();
        } else {
            self.play();
        }
    }

    fn stop(&mut self) {
        self.online_request = None;
        self.playing = false;
        self.audio.stop();
        self.position = 0.0;
    }

    fn next_track(&mut self, automatic: bool) {
        if self.tracks.is_empty() {
            self.playing = false;
            return;
        }
        if automatic && !self.repeat && self.current == Some(self.tracks.len() - 1) {
            self.stop();
            return;
        }
        let next = if self.shuffle {
            let mut value = (self.rng >> 33) as usize % self.tracks.len();
            if self.tracks.len() > 1 && self.current == Some(value) {
                value = (value + 1) % self.tracks.len();
            }
            self.rng = self
                .rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            value
        } else {
            match self.current {
                Some(i) if i + 1 < self.tracks.len() => i + 1,
                Some(_) => 0,
                None => self.selected.min(self.tracks.len() - 1),
            }
        };
        self.play_index(next);
    }

    fn previous_track(&mut self) {
        if self.position > 3.0 {
            self.seek_to(0.0);
            return;
        }
        if self.tracks.is_empty() {
            return;
        }
        let previous = match self.current {
            Some(0) | None => self.tracks.len() - 1,
            Some(i) => i - 1,
        };
        self.play_index(previous);
    }

    fn seek_to(&mut self, secs: f64) {
        let length = self.current_length();
        if length <= 0.0 || self.online_request.is_some() {
            return;
        }
        let target = secs.clamp(0.0, (length - 0.01).max(0.0));
        if self.audio.seek(target) {
            self.position = target;
        } else {
            self.load_current(target, self.playing);
        }
    }

    fn seek_relative(&mut self, delta: f64) {
        self.seek_to(self.position + delta);
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.audio.set_volume(self.volume);
    }

    fn set_balance(&mut self, balance: f32) {
        self.balance = balance.clamp(-1.0, 1.0);
        self.eq.set_balance(self.balance);
    }

    fn add_paths(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let before = self.tracks.len();
        for path in paths {
            let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
                continue;
            };
            if MUSIC_TYPES.contains(&extension.to_ascii_lowercase().as_str()) {
                self.tracks.push(Track::from_path(path));
            }
        }
        let added = self.tracks.len() - before;
        if added > 0 {
            self.selected = before;
            self.scroll_to(before);
            self.set_status(format!(
                "Added {added} track{}",
                if added == 1 { "" } else { "s" }
            ));
        } else {
            self.set_status("No playable music files were found there");
        }
    }

    fn add_files_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Music", MUSIC_TYPES)
            .pick_files()
        {
            self.add_paths(files);
        }
    }

    fn remove_selected(&mut self) {
        if self.tracks.is_empty() {
            return;
        }
        let index = self.selected.min(self.tracks.len() - 1);
        self.tracks.remove(index);
        if self.current == Some(index) {
            self.current = None;
            self.audio_info = None;
            self.stop();
        } else if let Some(current) = self.current {
            if current > index {
                self.current = Some(current - 1);
            }
        }
        self.selected = self.selected.min(self.tracks.len().saturating_sub(1));
    }

    fn sort_by_artist(&mut self) {
        let mut indexed: Vec<_> = std::mem::take(&mut self.tracks)
            .into_iter()
            .enumerate()
            .collect();
        indexed.sort_by_cached_key(|(_, track)| {
            (track.artist.to_lowercase(), track.title.to_lowercase())
        });
        let old_current = self.current;
        let old_selected = self.selected;
        for (new_index, (old_index, track)) in indexed.into_iter().enumerate() {
            if Some(old_index) == old_current {
                self.current = Some(new_index);
            }
            if old_index == old_selected {
                self.selected = new_index;
            }
            self.tracks.push(track);
        }
        self.scroll_to(self.selected);
        self.set_status("Playlist sorted by artist");
    }

    fn scroll_to(&mut self, index: usize) {
        let top = index as f32 * PLAYLIST_ROW;
        let bottom = top + PLAYLIST_ROW;
        self.scroll = self
            .scroll
            .clamp((bottom - self.playlist_view_height).max(0.0), top);
    }

    // -- optional YouTube Music ------------------------------------------------

    fn start_search(&mut self) {
        let query = self.yt_query.trim().to_owned();
        if query.is_empty() {
            self.yt_error = Some("Type a song or artist first".to_owned());
            return;
        }
        if !self.yt_enabled || self.yt_searching {
            return;
        }
        if let Some(song) = ytmusic::song_from_link(&query) {
            self.yt_results = vec![song];
            self.yt_selected = 0;
            self.yt_scroll = 0.0;
            self.yt_error = None;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        ytmusic::spawn_search(query, tx);
        self.yt_rx = Some(rx);
        self.yt_searching = true;
        self.yt_error = None;
        self.yt_results.clear();
        self.yt_selected = 0;
        self.yt_scroll = 0.0;
    }

    fn poll_search(&mut self) {
        let Some(rx) = &self.yt_rx else { return };
        match rx.try_recv() {
            Ok(Ok(songs)) => {
                self.yt_results = songs;
                self.yt_selected = 0;
                self.yt_scroll = 0.0;
                self.yt_searching = false;
                self.yt_rx = None;
            }
            Ok(Err(err)) => {
                self.yt_error = Some(err);
                self.yt_searching = false;
                self.yt_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.yt_error = Some("The search helper stopped unexpectedly".to_owned());
                self.yt_searching = false;
                self.yt_rx = None;
            }
        }
    }

    fn queue_yt_song(&mut self, index: usize) -> Option<usize> {
        let song = self.yt_results.get(index)?;
        let index = self
            .tracks
            .iter()
            .position(|track| track.video_id.as_deref() == Some(song.video_id.as_str()));
        if index.is_some() {
            return index;
        }
        self.tracks.push(Track::from_youtube(song));
        Some(self.tracks.len() - 1)
    }

    fn play_yt_song(&mut self, index: usize) {
        if let Some(index) = self.queue_yt_song(index) {
            self.play_index(index);
        }
    }

    fn add_yt_song(&mut self, index: usize) {
        if let Some(index) = self.queue_yt_song(index) {
            self.scroll_to(index);
            self.set_status("YouTube Music track is in your playlist");
        }
    }

    // -- input ----------------------------------------------------------------

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
            self.add_files_dialog();
        }
        let (space, left, right, up, down, escape) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if space {
            self.toggle_play();
        }
        if left {
            self.seek_relative(-5.0);
        }
        if right {
            self.seek_relative(5.0);
        }
        if up {
            let volume = self.volume + 0.05;
            self.set_volume(volume);
        }
        if down {
            let volume = self.volume - 0.05;
            self.set_volume(volume);
        }
        if escape {
            if self.presets_open {
                self.presets_open = false;
            } else {
                self.stop();
            }
        }
    }

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        self.add_paths(paths);
    }

    fn tick(&mut self, ctx: &egui::Context) {
        self.poll_search();
        self.poll_online_audio();
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.2);
        self.last_tick = now;
        self.phase += dt;

        if self.playing {
            if let Some(position) = self.audio.position() {
                self.position = position;
            }
            if self.audio.ended() {
                self.next_track(true);
            }
        }

        let source = if self.playing {
            self.eq.levels()
        } else {
            [0.0; 24]
        };
        for (i, target) in source.into_iter().enumerate() {
            self.levels[i] = (self.levels[i] - dt * 2.6).max(target);
            self.peaks[i] = (self.peaks[i] - dt * 0.55).max(self.levels[i]);
        }

        let repaint =
            if self.shot.is_some() || self.playing || self.peaks.iter().any(|&peak| peak > 0.0) {
                Duration::from_millis(16)
            } else {
                Duration::from_millis(100)
            };
        ctx.request_repaint_after(repaint);
    }

    fn draw(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BODY_BOTTOM))
            .show(ctx, |ui| {
                let view = ui.available_size();
                let fixed = MAIN_H + if self.show_eq { GAP + EQ_H } else { 0.0 };
                let has_secondary = self.show_pl || self.show_library || self.show_yt;
                let (scale, split) = stack_scale(view, has_secondary);
                let other_panels = if self.show_library {
                    GAP + LIBRARY_H
                } else {
                    0.0
                } + if self.show_yt { GAP + YT_H } else { 0.0 };
                let playlist_space =
                    view.y / scale - if split { other_panels } else { fixed + GAP };
                let playlist_height = if split {
                    playlist_space.max(PLAYLIST_MIN)
                } else {
                    playlist_space.clamp(PLAYLIST_MIN, PL_H)
                };
                let secondary = other_panels
                    + if self.show_pl {
                        GAP + playlist_height
                    } else {
                        0.0
                    };
                let height = if split {
                    fixed.max(secondary - GAP)
                } else {
                    fixed + secondary
                };
                let reveal = self.reveal_panel.take();
                paint::set_scale(scale);

                let mut draw_stack = |ui: &mut egui::Ui| {
                    let origin = ui.cursor().min;
                    ui.allocate_space(Vec2::new(view.x, s(height)));
                    let p = ui.painter().clone();
                    self.draw_main(ui, &p, origin, 0.0);
                    if self.show_eq {
                        self.draw_equalizer(ui, &p, origin, MAIN_H + GAP);
                    }
                    let (other, mut y) = if split {
                        (pos(origin, BW + GAP, 0.0), -GAP)
                    } else {
                        (origin, fixed)
                    };
                    if self.show_pl {
                        y += GAP;
                        self.draw_playlist(ui, &p, other, y, playlist_height);
                        y += playlist_height;
                    }
                    if self.show_library {
                        y += GAP;
                        self.draw_library(ui, &p, other, y);
                        if reveal == Some(OptionalPanel::Library) {
                            ui.scroll_to_rect(
                                base_rect(other, 0.0, y, BW, LIBRARY_H),
                                Some(egui::Align::Max),
                            );
                        }
                        y += LIBRARY_H;
                    }
                    if self.show_yt {
                        y += GAP;
                        self.draw_youtube(ui, &p, other, y);
                        if reveal == Some(OptionalPanel::YouTube) {
                            ui.scroll_to_rect(
                                base_rect(other, 0.0, y, BW, YT_H),
                                Some(egui::Align::Max),
                            );
                        }
                    }
                };
                if s(height) > view.y + 1.0 {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, draw_stack);
                } else {
                    draw_stack(ui);
                }
            });
    }

    fn draw_main(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, y: f32) {
        panel_frame(p, o, y, MAIN_H);
        let title = draw_title(ui, p, o, y, "WAVEAMP", true, self.show_yt);
        if title.drag {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title.youtube {
            self.show_yt = !self.show_yt;
            if self.show_yt {
                self.reveal_panel = Some(OptionalPanel::YouTube);
            }
        }

        // Left screen: time, play mark and spectrum.
        let lcd = base_rect(o, 16.0, 20.0, 90.0, 46.0);
        p.rect_filled(lcd, s(1.0), Color32::BLACK);
        p.rect_stroke(
            lcd,
            s(1.0),
            Stroke::new(1.0_f32, Color32::from_rgb(3, 3, 5)),
            StrokeKind::Inside,
        );
        lcd_grid(p, lcd, 20.0, 20.0);

        if self.playing {
            p.add(egui::Shape::convex_polygon(
                vec![pos(o, 25.0, 25.0), pos(o, 32.0, 29.0), pos(o, 25.0, 33.0)],
                GREEN,
                Stroke::NONE,
            ));
        } else {
            p.rect_filled(base_rect(o, 25.0, 26.0, 6.0, 6.0), 0, GREEN_DARK);
        }
        p.circle_filled(
            pos(o, 27.0, 36.0),
            s(1.4),
            if self.playing {
                AMBER
            } else {
                Color32::from_rgb(104, 82, 30)
            },
        );

        // Time display.
        let time = fmt_time(self.position);
        draw_seven_segment_time(&p.with_clip_rect(lcd), o, 38.0, 24.0, &time);
        // Spectrum.
        draw_spectrum(p, o, &self.levels, &self.peaks);

        // The track name screen.
        let marquee = base_rect(o, 110.0, 20.0, 148.0, 18.0);
        p.rect_filled(marquee, s(1.0), Color32::BLACK);
        p.rect_stroke(
            marquee,
            s(1.0),
            Stroke::new(1.0_f32, Color32::from_rgb(4, 4, 7)),
            StrokeKind::Inside,
        );
        lcd_grid(p, marquee, 24.0, 24.0);
        let track_text = self
            .current
            .or_else(|| (!self.tracks.is_empty()).then_some(self.selected))
            .and_then(|index| self.tracks.get(index))
            .map_or_else(
                || IDLE_HINT.to_owned(),
                |track| {
                    if track.artist.is_empty() {
                        track.title.clone()
                    } else {
                        format!("{} / {}", track.title, track.artist)
                    }
                },
            );
        let clip = p.with_clip_rect(marquee.shrink(s(1.5)).intersect(p.clip_rect()));
        let pixel = s(0.94);
        let unicode_text = (!track_text.is_ascii()).then(|| {
            clip.layout_no_wrap(
                track_text.clone(),
                FontId::new(s(7.4), FontFamily::Proportional),
                GREEN,
            )
        });
        let full_width = unicode_text.as_ref().map_or_else(
            || font::cells(&track_text) * font::step(pixel),
            |text| text.size().x,
        );
        let available = marquee.width() - s(5.0);
        let start = marquee.left() + s(3.0);
        let spacing = full_width + s(27.0);
        let shift = if full_width > available {
            let elapsed = (self.phase - self.last_track_change - 2.0).max(0.0);
            (s(17.0) * elapsed) % spacing
        } else {
            0.0
        };
        for x in [start - shift, start - shift + spacing] {
            if x >= marquee.right() {
                break;
            }
            if let Some(text) = &unicode_text {
                clip.galley(
                    Pos2::new(x, marquee.center().y - text.size().y * 0.5),
                    text.clone(),
                    GREEN,
                );
            } else {
                font::led_text_var(
                    &clip,
                    &track_text,
                    Pos2::new(x, marquee.center().y),
                    pixel,
                    GREEN,
                    Align2::LEFT_CENTER,
                );
            }
        }

        let (rate, channels, kbps) = self.audio_info.unwrap_or_default();
        let bitrate = kbps.map_or_else(|| "--".to_owned(), |value| value.to_string());
        let rate = if rate > 0 {
            format!("{:.1}", f64::from(rate) / 1000.0)
        } else {
            "--".to_owned()
        };
        draw_readout_chip(p, o, 110.0, 42.0, &bitrate);
        draw_readout_chip(p, o, 159.0, 42.0, &rate);
        for (x, label, color) in [
            (137.0, "kbps", TEXT),
            (186.0, "kHz", TEXT),
            (
                211.0,
                "MONO",
                if channels == 1 { GREEN } else { Color32::GRAY },
            ),
            (
                234.0,
                "STEREO",
                if channels == 2 { GREEN } else { Color32::GRAY },
            ),
        ] {
            font::led_text_var(
                p,
                label,
                pos(o, x, 48.5),
                s(0.64),
                color,
                Align2::LEFT_CENTER,
            );
        }

        let volume_area = base_rect(o, 112.0, 58.5, 54.0, 9.5);
        if let Some(value) = thin_slider(ui, p, volume_area, self.volume, GREEN_DARK, "Volume") {
            self.set_volume(value);
        }
        let balance_area = base_rect(o, 173.0, 58.5, 37.0, 9.5);
        if let Some(value) = thin_slider(
            ui,
            p,
            balance_area,
            (self.balance + 1.0) * 0.5,
            BLUE_ACCENT,
            "Balance",
        ) {
            self.set_balance(value * 2.0 - 1.0);
        }
        let eq_rect = base_rect(o, 213.0, 58.0, 19.0, 10.0);
        if mini_toggle(ui, p, eq_rect, "eq-toggle", "EQ", self.show_eq).clicked() {
            self.show_eq = !self.show_eq;
        }
        let pl_rect = base_rect(o, 234.0, 58.0, 20.0, 10.0);
        if mini_toggle(ui, p, pl_rect, "pl-toggle", "PL", self.show_pl).clicked() {
            self.show_pl = !self.show_pl;
        }

        let seek_area = base_rect(o, 13.0, 72.0, 245.0, 9.0);
        let length = self.current_length();
        let position = if length > 0.0 {
            (self.position / length).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if let Some(value) = thin_slider(ui, p, seek_area, position, GOLD, "Seek") {
            // Commit when the drag ends so audio decoders don't restart on every mouse move.
            self.seek_to(f64::from(value) * length);
        }

        // Transport.
        let row_y = 86.0;
        if skin_icon_button(
            ui,
            p,
            base_rect(o, 14.0, row_y, 20.0, 16.0),
            "prev",
            "Previous",
        )
        .clicked()
        {
            self.previous_track();
        }
        if skin_icon_button(ui, p, base_rect(o, 36.0, row_y, 20.0, 16.0), "play", "Play").clicked()
        {
            self.play();
        }
        if skin_icon_button(
            ui,
            p,
            base_rect(o, 58.0, row_y, 20.0, 16.0),
            "pause",
            "Pause",
        )
        .clicked()
        {
            self.pause();
        }
        if skin_icon_button(ui, p, base_rect(o, 80.0, row_y, 20.0, 16.0), "stop", "Stop").clicked()
        {
            self.stop();
        }
        if skin_icon_button(
            ui,
            p,
            base_rect(o, 102.0, row_y, 20.0, 16.0),
            "next",
            "Next",
        )
        .clicked()
        {
            self.next_track(false);
        }
        let eject = skin_icon_button(
            ui,
            p,
            base_rect(o, 126.0, row_y, 22.0, 16.0),
            "eject",
            "Open music files",
        );
        if eject.clicked() {
            self.add_files_dialog();
        }
        let shuffle = classic_button(
            ui,
            p,
            base_rect(o, 160.0, row_y, 44.0, 16.0),
            "shuffle",
            Some("SHUFFLE"),
            self.shuffle,
            true,
        );
        if shuffle.clicked() {
            self.shuffle = !self.shuffle;
            self.set_status(if self.shuffle {
                "Shuffle on"
            } else {
                "Shuffle off"
            });
        }
        let repeat = classic_button(
            ui,
            p,
            base_rect(o, 207.0, row_y, 22.0, 16.0),
            "repeat",
            None,
            self.repeat,
            true,
        );
        draw_repeat(p, repeat.rect.center(), DARK_TEXT);
        if repeat.clicked() {
            self.repeat = !self.repeat;
            self.set_status(if self.repeat {
                "Repeat on"
            } else {
                "Repeat off"
            });
        }
        let library = classic_button(
            ui,
            p,
            base_rect(o, 232.0, row_y, 26.0, 16.0),
            "library",
            Some("LIB"),
            self.show_library,
            true,
        )
        .on_hover_text("Music library and album art");
        if library.clicked() {
            self.show_library = !self.show_library;
            if self.show_library {
                self.reveal_panel = Some(OptionalPanel::Library);
            }
        }

        let status = if self.online_request.is_some() {
            Some("Loading YouTube Music audio…")
        } else {
            self.status_text()
        };
        if let Some(status) = status {
            p.with_clip_rect(base_rect(o, 8.0, 103.0, 252.0, 11.0).intersect(p.clip_rect()))
                .text(
                    pos(o, 14.0, 108.5),
                    Align2::LEFT_CENTER,
                    status,
                    FontId::new(s(4.5), FontFamily::Proportional),
                    AMBER,
                );
        }
    }

    fn draw_equalizer(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, y: f32) {
        panel_frame(p, o, y, EQ_H);
        let title = draw_title(ui, p, o, y, "WAVEAMP EQUALIZER", false, false);
        if title.drag {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title.close {
            self.show_eq = false;
        }

        draw_eq_curve(p, o, y, &self.gains);
        let on = led_toggle(
            ui,
            p,
            base_rect(o, 12.0, y + 15.0, 29.0, 13.0),
            "eq-on",
            "ON",
            self.eq_on,
        );
        if on.clicked() {
            self.eq_on = !self.eq_on;
            self.apply_eq();
            self.set_status(if self.eq_on {
                "Equalizer on"
            } else {
                "Equalizer off"
            });
        }
        let presets = classic_button(
            ui,
            p,
            base_rect(o, 210.0, y + 15.0, 47.0, 13.0),
            "presets",
            Some("PRESETS"),
            self.presets_open,
            true,
        );
        if presets.clicked() {
            self.presets_open = !self.presets_open;
        }

        let db_text = |p: &egui::Painter, x: f32, yy: f32, text: &str| {
            font::led_text_var(p, text, pos(o, x, yy), s(0.66), GOLD, Align2::LEFT_CENTER);
        };
        db_text(p, 40.0, y + 37.5, "+12db");
        db_text(p, 40.0, y + 63.0, "+0db");
        db_text(p, 40.0, y + 88.5, "-12db");

        // Dashed guides across the fader field.
        for yy in [y + 36.0, y + 63.0, y + 90.0] {
            dashed_line(
                p,
                o,
                12.0,
                255.0,
                yy,
                Color32::from_rgb(120, 124, 142),
                4.0,
                2.0,
                63.0,
            );
        }

        if let Some(value) = eq_fader(
            ui,
            p,
            o,
            26.0,
            (y + 36.0)..=(y + 90.0),
            self.preamp,
            "preamp",
        ) {
            self.preamp = value;
            self.apply_eq();
        }

        for (band, x) in BAND_X.into_iter().enumerate() {
            if let Some(value) = eq_fader(
                ui,
                p,
                o,
                x,
                (y + 36.0)..=(y + 90.0),
                self.gains[band],
                &format!("band-{band}"),
            ) {
                self.gains[band] = value;
                self.eq.set_gain(band, value);
                self.preset = 0;
            }
        }

        // Bottom labels.
        font::led_text_var(
            p,
            "PREAMP",
            pos(o, 12.0, y + 100.0),
            s(0.55),
            Color32::from_rgb(200, 202, 214),
            Align2::LEFT_CENTER,
        );
        for (label, x) in BAND_LABEL.into_iter().zip(BAND_X) {
            font::led_text_var(
                p,
                label,
                pos(o, x, y + 100.0),
                s(0.55),
                Color32::from_rgb(200, 202, 214),
                Align2::CENTER_CENTER,
            );
        }

        if self.presets_open {
            let menu_area = base_rect(o, 198.0, y + 30.0, 60.0, 80.0);
            let menu_position = menu_area.min;
            let clicked = egui::Area::new(ui.id().with("presets-menu"))
                .order(egui::Order::Foreground)
                .fixed_pos(menu_position)
                .show(ui.ctx(), |ui| {
                    let mut choice = None;
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(s(52.0));
                        for (index, name) in PRESET_NAMES.iter().enumerate() {
                            if ui
                                .selectable_label(
                                    index == self.preset,
                                    egui::RichText::new(*name).size(s(6.5)),
                                )
                                .clicked()
                            {
                                choice = Some(index);
                            }
                        }
                    });
                    choice
                })
                .inner;
            if let Some(index) = clicked {
                self.preset = index;
                self.gains = PRESETS[index];
                self.preamp = if index == 0 { 0.0 } else { -2.0 };
                self.eq_on = true;
                self.apply_eq();
                self.presets_open = false;
                self.set_status(format!("Preset: {}", PRESET_NAMES[index]));
            }
        }
    }

    fn draw_playlist(
        &mut self,
        ui: &mut egui::Ui,
        p: &egui::Painter,
        o: Pos2,
        y: f32,
        height: f32,
    ) {
        panel_frame(p, o, y, height);
        let title = draw_title(ui, p, o, y, "WAVEAMP PLAYLIST", false, false);
        if title.drag {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title.close {
            self.show_pl = false;
        }

        let compact = height < 85.0;
        let list_height = height - if compact { 43.0 } else { PLAYLIST_CHROME };
        if self.playlist_view_height != list_height {
            self.playlist_view_height = list_height;
            self.scroll_to(self.selected);
        }
        let list = base_rect(o, 9.0, y + 16.0, 243.0, list_height);
        p.rect_filled(list, 0, Color32::BLACK);
        p.rect_stroke(
            list,
            0,
            Stroke::new(1.0_f32, Color32::from_rgb(4, 4, 6)),
            StrokeKind::Inside,
        );

        if self.tracks.is_empty() {
            p.text(
                list.center(),
                Align2::CENTER_CENTER,
                "Add or drop music files here",
                FontId::new(s(6.1), FontFamily::Proportional),
                TEXT,
            );
        }
        let row_h = PLAYLIST_ROW;
        let content = self.tracks.len() as f32 * row_h;
        let max_scroll = (content - list_height).max(0.0);
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            if list.contains(pointer) {
                let dy = ui.ctx().input_mut(|i| {
                    let value = i.smooth_scroll_delta.y;
                    if max_scroll > 0.0 {
                        i.smooth_scroll_delta.y = 0.0;
                    }
                    value
                });
                if dy.abs() > 0.0 {
                    self.scroll = (self.scroll - dy * 0.35).clamp(0.0, max_scroll);
                }
            }
        }
        self.scroll = self.scroll.clamp(0.0, max_scroll);

        let list_painter = p.with_clip_rect(list.shrink(s(1.0)));
        let mut clicked_row: Option<usize> = None;
        let mut double_row: Option<usize> = None;
        for index in 0..self.tracks.len() {
            let row_y = y + 16.0 + index as f32 * row_h - self.scroll;
            if row_y + row_h <= y + 16.0 || row_y >= y + 16.0 + list_height {
                continue;
            }
            let row = base_rect(o, 9.0, row_y, 243.0, row_h);
            let visible = row.intersect(list);
            let resp = ui.interact(visible, ui.id().with(("track", index)), Sense::click());
            let is_current = self.current == Some(index);
            let is_selected = self.selected == index;

            if is_current {
                list_painter.rect_filled(visible, 0, Color32::from_rgb(0, 58, 0));
            } else if is_selected {
                list_painter.rect_filled(visible, 0, Color32::from_rgb(0, 38, 18));
            } else if resp.hovered() {
                list_painter.rect_filled(visible, 0, Color32::from_rgb(0, 26, 0));
            }

            let track = &self.tracks[index];
            let line = track.line(index + 1);
            let color = if is_current && self.playing {
                Color32::WHITE
            } else {
                GREEN
            };
            let text_y = row.center().y;
            let title_area =
                Rect::from_min_max(list.min, Pos2::new(list.right() - s(34.0), list.bottom()));
            list_painter.with_clip_rect(title_area).text(
                Pos2::new(row.left() + s(4.0), text_y),
                Align2::LEFT_CENTER,
                line,
                FontId::new(s(7.1), FontFamily::Proportional),
                color,
            );
            list_painter.text(
                Pos2::new(row.right() - s(3.0), text_y),
                Align2::RIGHT_CENTER,
                fmt_long(track.length),
                FontId::new(s(7.1), FontFamily::Monospace),
                if is_current { Color32::WHITE } else { GREEN },
            );

            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                clicked_row = Some(index);
            }
            if resp.double_clicked() {
                double_row = Some(index);
            }
        }
        if let Some(index) = clicked_row {
            self.selected = index;
        }
        if let Some(index) = double_row {
            self.play_index(index);
        }

        // Scrollbar.
        let bar = base_rect(o, 253.0, y + 17.0, 8.0, list_height - 2.0);
        p.rect_filled(bar, 0, Color32::from_rgb(22, 22, 34));
        if max_scroll > 0.0 {
            let thumb_h = (bar.height() * (list_height / content)).max(s(16.0));
            let travel = bar.height() - thumb_h;
            let thumb_y = bar.top() + travel * self.scroll / max_scroll;
            let thumb = Rect::from_min_size(
                Pos2::new(bar.left() + s(1.0), thumb_y),
                Vec2::new(bar.width() - s(2.0), thumb_h),
            );
            paint::gradient(p, thumb, SILVER_TOP, SILVER_BOTTOM);
            let response = ui.interact(
                bar,
                ui.id().with("playlist-scrollbar"),
                Sense::click_and_drag(),
            );
            if response.clicked() || response.dragged() {
                if let Some(pointer) = response.interact_pointer_pos() {
                    self.scroll = (((pointer.y - bar.top() - thumb_h * 0.5) / travel) * max_scroll)
                        .clamp(0.0, max_scroll);
                }
            }
        }

        let footer = y + height - if compact { 22.0 } else { 34.0 };
        let add = base_rect(o, 11.0, footer, 38.0, 18.0);
        if classic_button(ui, p, add, "add", Some("ADD FILES"), false, true).clicked() {
            self.add_files_dialog();
        }
        let rem = base_rect(o, 53.0, footer, 36.0, 18.0);
        if classic_button(
            ui,
            p,
            rem,
            "rem",
            Some("REMOVE"),
            false,
            !self.tracks.is_empty(),
        )
        .clicked()
        {
            self.remove_selected();
        }
        let sort = base_rect(o, 93.0, footer, 28.0, 18.0);
        if classic_button(
            ui,
            p,
            sort,
            "sort",
            Some("SORT"),
            false,
            !self.tracks.is_empty(),
        )
        .clicked()
        {
            self.sort_by_artist();
        }

        // Time box.
        let time_box = base_rect(o, 128.0, footer - 1.0, 82.0, 12.0);
        p.rect_filled(time_box, s(0.5), Color32::BLACK);
        font::led_text_var(
            p,
            &format!(
                "{}/{}",
                fmt_time(self.position),
                fmt_time(self.total_length())
            ),
            pos(o, 131.0, footer + 5.0),
            s(0.72),
            GREEN,
            Align2::LEFT_CENTER,
        );
        let total_label = match self.tracks.len() {
            1 => "1 track".to_owned(),
            count => format!("{count} tracks"),
        };
        p.text(
            pos(o, 130.0, footer + 16.0),
            Align2::LEFT_CENTER,
            total_label,
            FontId::new(s(5.5), FontFamily::Proportional),
            TEXT,
        );
        if !compact {
            p.text(
                pos(o, 12.0, footer + 26.0),
                Align2::LEFT_CENTER,
                "Drop music files here or double-click a track to play",
                FontId::new(s(5.1), FontFamily::Proportional),
                TEXT,
            );
        }
    }

    fn draw_library(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, y: f32) {
        panel_frame(p, o, y, LIBRARY_H);
        let title = draw_title(ui, p, o, y, "MUSIC LIBRARY", false, false);
        if title.drag {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title.close {
            self.show_library = false;
        }

        let query = base_rect(o, 12.0, y + 19.0, 171.0, 14.0);
        ui.put(
            query,
            egui::TextEdit::singleline(&mut self.library_query)
                .hint_text("Filter by title, artist or album")
                .font(FontId::new(s(6.2), FontFamily::Proportional)),
        );
        let add = base_rect(o, 188.0, y + 19.0, 67.0, 14.0);
        if classic_button(ui, p, add, "library-files", Some("ADD FOLDER"), false, true).clicked() {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                let mut pending = vec![folder];
                let mut files = Vec::new();
                while let Some(folder) = pending.pop() {
                    if let Ok(entries) = std::fs::read_dir(folder) {
                        for entry in entries.flatten() {
                            if let Ok(kind) = entry.file_type() {
                                if kind.is_dir() {
                                    pending.push(entry.path());
                                } else if kind.is_file() {
                                    files.push(entry.path());
                                }
                            }
                        }
                    }
                }
                files.sort();
                self.add_paths(files);
            }
        }

        let cover = base_rect(o, 12.0, y + 40.0, 65.0, 65.0);
        let track = self.tracks.get(self.selected);
        let path = track.and_then(|track| track.path.clone());
        if self.cover_path != path {
            self.cover = path
                .as_deref()
                .and_then(|path| library::cover_texture(ui.ctx(), path));
            self.cover_path = path;
        }
        if let Some(texture) = &self.cover {
            let factor =
                (cover.width() / texture.size_vec2().x).min(cover.height() / texture.size_vec2().y);
            p.rect_filled(cover, 1, OUTER);
            p.image(
                texture.id(),
                Rect::from_center_size(cover.center(), texture.size_vec2() * factor),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            paint::gradient(p, cover, Color32::from_rgb(54, 68, 83), OUTER);
            p.circle_stroke(cover.center(), s(19.0), Stroke::new(s(0.8), GOLD));
            p.circle_stroke(cover.center(), s(13.0), Stroke::new(s(0.5), GOLD));
            p.circle_filled(cover.center(), s(3.0), GOLD);
        }
        if let Some(track) = track {
            let title_rect = base_rect(o, 12.0, y + 107.0, 65.0, 33.0);
            let label = if track.album.is_empty() {
                &track.title
            } else {
                &track.album
            };
            p.with_clip_rect(title_rect).text(
                title_rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::new(s(5.6), FontFamily::Proportional),
                TEXT,
            );
        }

        let list = base_rect(o, 83.0, y + 40.0, 172.0, 98.0);
        p.rect_filled(list, 1, OUTER);
        let query = self.library_query.trim().to_lowercase();
        let mut pick = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("library-tracks")
                .max_height(list.height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (index, track) in self.tracks.iter().enumerate() {
                        if track.video_id.is_some()
                            || ![&track.title, &track.artist, &track.album]
                                .iter()
                                .any(|field| field.to_lowercase().contains(&query))
                        {
                            continue;
                        }
                        let label = egui::RichText::new(track.line(index + 1)).size(s(6.5));
                        let response = ui.selectable_label(self.selected == index, label);
                        if response.double_clicked() {
                            pick = Some((index, true));
                        } else if response.clicked() {
                            pick = Some((index, false));
                        }
                    }
                });
        });
        if let Some((index, play)) = pick {
            self.selected = index;
            self.scroll_to(index);
            if play {
                self.play_index(index);
            }
        }
    }

    fn draw_youtube(&mut self, ui: &mut egui::Ui, p: &egui::Painter, o: Pos2, y: f32) {
        panel_frame(p, o, y, YT_H);
        let title = draw_title(ui, p, o, y, "YOUTUBE MUSIC  (OPTIONAL)", false, false);
        if title.drag {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if title.close {
            self.show_yt = false;
        }

        p.text(
            pos(o, 12.0, y + 19.0),
            Align2::LEFT_CENTER,
            "Search songs or paste a YouTube Music link.",
            FontId::new(s(4.6), FontFamily::Proportional),
            Color32::from_rgb(158, 164, 180),
        );

        let toggle = led_toggle(
            ui,
            p,
            base_rect(o, 12.0, y + 27.0, 44.0, 14.0),
            "yt-enable",
            "ENABLE",
            self.yt_enabled,
        );
        if toggle.clicked() {
            self.yt_enabled = !self.yt_enabled;
            if !self.yt_enabled {
                self.yt_results.clear();
                self.yt_error = None;
                self.yt_rx = None;
                self.yt_searching = false;
                self.online_audio = None;
                if self
                    .current
                    .and_then(|index| self.tracks.get(index))
                    .is_some_and(|track| track.video_id.is_some())
                {
                    self.stop();
                }
            }
        }

        if self.yt_enabled {
            let field = base_rect(o, 60.0, y + 27.0, 154.0, 14.0);
            let input = ui.put(
                field,
                egui::TextEdit::singleline(&mut self.yt_query)
                    .hint_text("Song, artist or link")
                    .font(FontId::new(s(5.6), FontFamily::Proportional))
                    .margin(Vec2::new(s(2.0), s(1.0))),
            );
            let search = classic_button(
                ui,
                p,
                base_rect(o, 218.0, y + 27.0, 37.0, 14.0),
                "yt-search",
                Some("SEARCH"),
                false,
                !self.yt_searching,
            );
            if search.clicked()
                || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                self.start_search();
            }
        } else {
            p.text(
                pos(o, 62.0, y + 34.0),
                Align2::LEFT_CENTER,
                "Optional online connection is off",
                FontId::new(s(4.8), FontFamily::Proportional),
                Color32::from_rgb(130, 136, 152),
            );
        }

        let results = base_rect(o, 12.0, y + 45.0, 243.0, 99.0);
        p.rect_filled(results, 0, Color32::BLACK);
        p.rect_stroke(
            results,
            0,
            Stroke::new(1.0_f32, Color32::from_rgb(4, 4, 6)),
            StrokeKind::Inside,
        );

        if !self.yt_enabled {
            p.text(
                results.center(),
                Align2::CENTER_CENTER,
                "Turn on ENABLE to search YouTube Music",
                FontId::new(s(5.6), FontFamily::Proportional),
                Color32::from_rgb(90, 96, 112),
            );
        } else if self.yt_searching {
            p.text(
                results.center(),
                Align2::CENTER_CENTER,
                "Searching YouTube Music\u{2026}",
                FontId::new(s(5.8), FontFamily::Proportional),
                GREEN,
            );
        } else if let Some(error) = self
            .yt_error
            .as_ref()
            .filter(|_| self.yt_results.is_empty())
        {
            p.text(
                Pos2::new(results.left() + s(6.0), results.top() + s(8.0)),
                Align2::LEFT_TOP,
                error,
                FontId::new(s(5.2), FontFamily::Proportional),
                AMBER,
            );
            p.text(
                Pos2::new(results.left() + s(6.0), results.top() + s(18.0)),
                Align2::LEFT_TOP,
                "Search again or paste another track link.",
                FontId::new(s(5.0), FontFamily::Proportional),
                Color32::from_rgb(150, 156, 172),
            );
        } else if self.yt_results.is_empty() {
            p.text(
                results.center(),
                Align2::CENTER_CENTER,
                "Search results appear here",
                FontId::new(s(5.6), FontFamily::Proportional),
                Color32::from_rgb(90, 96, 112),
            );
        } else {
            let row_h = 16.0;
            let content = self.yt_results.len() as f32 * row_h;
            let max_scroll = (content - 99.0).max(0.0);
            if let Some(pointer) = ui.ctx().pointer_hover_pos() {
                if results.contains(pointer) {
                    let dy = ui.ctx().input_mut(|i| {
                        let value = i.smooth_scroll_delta.y;
                        if max_scroll > 0.0 {
                            i.smooth_scroll_delta.y = 0.0;
                        }
                        value
                    });
                    if dy.abs() > 0.0 {
                        self.yt_scroll = (self.yt_scroll - dy * 0.35).clamp(0.0, max_scroll);
                    }
                }
            }
            self.yt_scroll = self.yt_scroll.clamp(0.0, max_scroll);
            let lp = p.with_clip_rect(results.shrink(s(1.0)));
            let mut clicked: Option<usize> = None;
            let mut double: Option<usize> = None;
            for index in 0..self.yt_results.len() {
                let row_y = y + 45.0 + index as f32 * row_h - self.yt_scroll;
                let row = base_rect(o, 12.0, row_y, 243.0, row_h);
                if row.bottom() < results.top() || row.top() > results.bottom() {
                    continue;
                }
                let visible = row.intersect(results);
                let resp = ui.interact(visible, ui.id().with(("yt-row", index)), Sense::click());
                if index == self.yt_selected {
                    lp.rect_filled(visible, 0, Color32::from_rgb(0, 44, 0));
                } else if resp.hovered() {
                    lp.rect_filled(visible, 0, Color32::from_rgb(0, 24, 0));
                }
                let song = &self.yt_results[index];
                lp.text(
                    Pos2::new(row.left() + s(4.0), row.center().y),
                    Align2::LEFT_CENTER,
                    if song.artist.is_empty() {
                        song.title.clone()
                    } else {
                        format!("{} - {}", song.artist, song.title)
                    },
                    FontId::new(s(5.6), FontFamily::Proportional),
                    if index == self.yt_selected {
                        Color32::WHITE
                    } else {
                        GREEN
                    },
                );
                lp.text(
                    Pos2::new(row.right() - s(4.0), row.center().y),
                    Align2::RIGHT_CENTER,
                    &song.duration,
                    FontId::new(s(5.2), FontFamily::Monospace),
                    Color32::from_rgb(120, 220, 120),
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    clicked = Some(index);
                }
                if resp.double_clicked() {
                    double = Some(index);
                }
            }
            if let Some(index) = clicked {
                self.yt_selected = index;
            }
            if let Some(index) = double {
                self.play_yt_song(index);
            }
            if max_scroll > 0.0 {
                let frac = 99.0 / content;
                let thumb_h = (results.height() * frac).max(s(14.0));
                let t = (self.yt_scroll / max_scroll).clamp(0.0, 1.0);
                let thumb_y = results.top() + (results.height() - thumb_h) * t;
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(results.right() - s(4.0), thumb_y),
                        Vec2::new(s(3.0), thumb_h),
                    ),
                    1,
                    Color32::from_rgb(90, 150, 90),
                );
            }
        }

        // Footer actions.
        let play = classic_button(
            ui,
            p,
            base_rect(o, 12.0, y + 148.0, 52.0, 14.0),
            "yt-play",
            Some("PLAY"),
            false,
            !self.yt_results.is_empty(),
        );
        if play.clicked() {
            self.play_yt_song(self.yt_selected);
        }
        let add = classic_button(
            ui,
            p,
            base_rect(o, 69.0, y + 148.0, 50.0, 14.0),
            "yt-add",
            Some("ADD TO LIST"),
            false,
            !self.yt_results.is_empty(),
        );
        if add.clicked() {
            self.add_yt_song(self.yt_selected);
        }
        let footer_status = if self.online_request.is_some() {
            Some(("Loading audio…", GREEN))
        } else {
            self.yt_error
                .as_deref()
                .filter(|_| !self.yt_results.is_empty())
                .map(|error| (error, AMBER))
        };
        if let Some((message, color)) = footer_status {
            let layout = p.layout(
                message.to_owned(),
                FontId::new(s(5.1), FontFamily::Proportional),
                color,
                s(128.0),
            );
            p.galley(pos(o, 126.0, y + 149.0), layout, color);
        }
    }
}

impl eframe::App for WaveApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_keys(ctx);
        self.dropped_files(ctx);
        self.tick(ctx);
        self.draw(ctx);

        #[cfg(target_os = "linux")]
        if self.startup_size_frames > 0 {
            self.startup_size_frames -= 1;
            if self.startup_size_frames == 0 {
                ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(Vec2::INFINITY));
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(MIN_PLAYER_SIZE));
            }
        }

        if let Some(shot) = &mut self.shot {
            shot.frames += 1;
            if shot.frames == 120 {
                shot.requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            if shot.requested {
                let image = ctx.input(|input| {
                    input.events.iter().find_map(|event| match event {
                        egui::Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                if let Some(image) = image {
                    if let Err(err) = save_png(&shot.path, &image) {
                        eprintln!("waveamp: {err}");
                        std::process::exit(1);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if shot.frames > 270 {
                    eprintln!("waveamp: screenshot request timed out");
                    std::process::exit(1);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Small drawing helpers (all shapes, no external images)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum OptionalPanel {
    Library,
    YouTube,
}

fn stack_scale(view: Vec2, has_secondary: bool) -> (f32, bool) {
    let split = has_secondary && view.x >= 640.0 && view.x >= view.y * 1.18;
    let virtual_width = if split { 2.0 * BW + GAP } else { BW };
    (view.x.max(1.0) / virtual_width, split)
}

fn pos(o: Pos2, x: f32, y: f32) -> Pos2 {
    Pos2::new(o.x + x * paint::scale(), o.y + y * paint::scale())
}

fn base_rect(o: Pos2, x: f32, y: f32, w: f32, h: f32) -> Rect {
    let scale = paint::scale();
    Rect::from_min_size(pos(o, x, y), Vec2::new(w * scale, h * scale))
}

fn panel_frame(p: &egui::Painter, o: Pos2, y: f32, height: f32) {
    let outer = base_rect(o, 0.0, y, BW, height);
    p.rect_filled(outer, s(2.6), OUTER);
    let inner = base_rect(o, 1.0, y + 1.0, BW - 2.0, height - 2.0);
    let body_painter = p.with_clip_rect(outer.intersect(p.clip_rect()));
    window_body(&body_painter, inner);
    p.rect_stroke(
        outer,
        s(2.6),
        Stroke::new(1.0_f32, Color32::from_rgb(5, 5, 8)),
        StrokeKind::Inside,
    );
}

struct TitleAction {
    drag: bool,
    close: bool,
    youtube: bool,
}

fn draw_title(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    o: Pos2,
    y: f32,
    title: &str,
    main: bool,
    yt_on: bool,
) -> TitleAction {
    let bar = base_rect(o, 0.0, y, BW, 13.0);
    paint::titlebar(p, bar, title);

    if main {
        let points = [
            (4.0, 7.0),
            (6.0, 7.0),
            (8.0, 4.0),
            (10.0, 9.0),
            (12.0, 6.0),
            (15.0, 6.0),
        ];
        p.add(egui::Shape::line(
            points
                .into_iter()
                .map(|(x, offset)| pos(o, x, y + offset))
                .collect(),
            Stroke::new(s(0.85), GOLD),
        ));
    }

    let drag_rect = base_rect(o, 0.0, y, 217.0, 13.0);
    let drag = ui.interact(
        drag_rect,
        ui.id().with(("title-drag", title)),
        Sense::drag(),
    );

    let mut youtube = false;
    if main {
        let yt_rect = base_rect(o, 242.0, y + 2.5, 16.0, 8.0);
        let resp = ui.interact(yt_rect, ui.id().with("yt-button"), Sense::click());
        paint::gradient(p, yt_rect, SILVER_TOP, SILVER_BOTTOM);
        p.rect_stroke(
            yt_rect,
            1,
            Stroke::new(1.0_f32, Color32::from_rgb(14, 15, 21)),
            StrokeKind::Inside,
        );
        if yt_on {
            p.circle_filled(
                Pos2::new(yt_rect.left() + s(2.2), yt_rect.center().y),
                s(1.2),
                GREEN,
            );
        }
        p.text(
            Pos2::new(yt_rect.center().x + s(1.0), yt_rect.center().y),
            Align2::CENTER_CENTER,
            "YT",
            FontId::new(s(4.2), FontFamily::Proportional),
            DARK_TEXT,
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let resp = resp.on_hover_text("YouTube Music (optional)");
        if resp.clicked() {
            youtube = true;
        }
    }

    let close = if main {
        false
    } else {
        let close_rect = base_rect(o, 249.0, y + 2.0, 9.0, 9.0);
        let response = ui.interact(close_rect, ui.id().with(("close", title)), Sense::click());
        paint::draw_close_box(p, close_rect, response.hovered());
        response.on_hover_text("Fold panel").clicked()
    };
    TitleAction {
        drag: drag.drag_started(),
        close,
        youtube,
    }
}

fn lcd_grid(p: &egui::Painter, rect: Rect, step_x: f32, step_y: f32) {
    let line = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 90, 24, 28));
    let mut x = rect.left() + step_x * paint::scale();
    while x < rect.right() {
        p.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            line,
        );
        x += step_x * paint::scale();
    }
    let mut y = rect.top() + step_y * paint::scale();
    while y < rect.bottom() {
        p.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            line,
        );
        y += step_y * paint::scale();
    }
}

fn draw_readout_chip(p: &egui::Painter, o: Pos2, x: f32, y: f32, text: &str) {
    let rect = base_rect(o, x, y, 22.0, 13.0);
    p.rect_filled(rect, s(1.0), Color32::BLACK);
    p.rect_stroke(
        rect,
        s(1.0),
        Stroke::new(1.0_f32, Color32::from_rgb(5, 5, 8)),
        StrokeKind::Inside,
    );
    font::led_text_var(
        p,
        text,
        rect.center(),
        s(0.92).min((rect.width() - s(2.0)) / (font::cells(text) * font::step(1.0))),
        GREEN,
        Align2::CENTER_CENTER,
    );
}

fn draw_seven_segment_time(p: &egui::Painter, o: Pos2, x: f32, y: f32, text: &str) {
    let digit_w = 8.0;
    let digit_h = 14.0;
    let gap = 2.0;
    let mut cursor = x;
    const DIGITS: [u8; 10] = [
        0b011_1111, 0b000_0110, 0b101_1011, 0b100_1111, 0b110_0110, 0b110_1101, 0b111_1101,
        0b000_0111, 0b111_1111, 0b110_1111,
    ];
    for ch in text.chars() {
        if ch == ':' {
            p.rect_filled(base_rect(o, cursor + 1.0, y + 3.5, 2.0, 2.4), 0, GREEN);
            p.rect_filled(base_rect(o, cursor + 1.0, y + 8.5, 2.0, 2.4), 0, GREEN);
            cursor += 4.0 + gap;
        } else if let Some(digit) = ch.to_digit(10) {
            draw_seven_digit(p, o, cursor, y, digit_w, digit_h, DIGITS[digit as usize]);
            cursor += digit_w + gap;
        }
    }
}

fn segment_rect(p: &egui::Painter, o: Pos2, x: f32, y: f32, w: f32, h: f32) {
    let glow = base_rect(o, x - 0.4, y - 0.4, w + 0.8, h + 0.8);
    p.rect_filled(
        glow,
        s(0.6),
        Color32::from_rgba_unmultiplied(0, 255, 40, 34),
    );
    p.rect_filled(base_rect(o, x, y, w, h), s(0.45), GREEN);
}

fn draw_seven_digit(p: &egui::Painter, o: Pos2, x: f32, y: f32, w: f32, h: f32, d: u8) {
    let t = 1.7;
    let inset = 0.9;
    let a = (d & 0b0001) != 0;
    let b = (d & 0b0010) != 0;
    let c = (d & 0b0100) != 0;
    let dd = (d & 0b1000) != 0;
    let e = (d & 0b0001_0000) != 0;
    let f = (d & 0b0010_0000) != 0;
    let g = (d & 0b0100_0000) != 0;

    if a {
        segment_rect(p, o, x + inset + t, y, w - 2.0 * (inset + t) + t, t);
    }
    if g {
        segment_rect(
            p,
            o,
            x + inset + t,
            y + h * 0.5 - t * 0.5,
            w - 2.0 * (inset + t) + t,
            t,
        );
    }
    if dd {
        segment_rect(p, o, x + inset + t, y + h - t, w - 2.0 * (inset + t) + t, t);
    }
    if f {
        segment_rect(p, o, x, y + inset + t, t, h * 0.5 - inset - 1.5 * t);
    }
    if b {
        segment_rect(p, o, x + w - t, y + inset + t, t, h * 0.5 - inset - 1.5 * t);
    }
    if e {
        segment_rect(p, o, x, y + h * 0.5 + t * 0.5, t, h * 0.5 - inset - 1.5 * t);
    }
    if c {
        segment_rect(
            p,
            o,
            x + w - t,
            y + h * 0.5 + t * 0.5,
            t,
            h * 0.5 - inset - 1.5 * t,
        );
    }
}

fn draw_spectrum(p: &egui::Painter, o: Pos2, levels: &[f32; 24], peaks: &[f32; 24]) {
    let left = 20.0;
    let right = 104.0;
    let bottom = 58.0;
    let top = 44.0;
    // Tiny grid.
    for i in 0..5 {
        let x = left + (right - left) * i as f32 / 4.0;
        p.line_segment(
            [pos(o, x, top), pos(o, x, bottom)],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 90, 30, 40)),
        );
    }
    for i in 0..4 {
        let y = top + (bottom - top) * i as f32 / 3.0;
        p.line_segment(
            [pos(o, left, y), pos(o, right, y)],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 90, 30, 40)),
        );
    }

    let bars = levels.len();
    let slot = (right - left) / bars as f32;
    for i in 0..bars {
        let level = levels[i % levels.len()];
        let peak = peaks[i % peaks.len()];
        let x = left + i as f32 * slot;
        let bar_w = (slot - 0.9).max(1.2);
        let height = (bottom - top) * level;
        let bar = base_rect(o, x, bottom - height, bar_w, height);
        let color = if level > 0.72 {
            AMBER
        } else if level > 0.36 {
            Color32::from_rgb(120, 255, 60)
        } else {
            GREEN
        };
        p.rect_filled(bar, 0, color);
        if peak > 0.02 {
            let peak_y = bottom - (bottom - top) * peak;
            p.rect_filled(
                base_rect(o, x, peak_y - 0.6, bar_w, 1.2),
                0,
                Color32::from_rgb(150, 156, 172),
            );
        }
    }
    // A tiny red peak dot, like the classic meter.
    p.rect_filled(base_rect(o, left - 1.5, top + 1.0, 1.8, 1.8), 0, RED);
}

fn thin_slider(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    area: Rect,
    value: f32,
    fill: Color32,
    id: &str,
) -> Option<f32> {
    let resp = ui
        .interact(area, ui.id().with(id), Sense::click_and_drag())
        .on_hover_text(id);
    let inset = s(3.75);
    let left = area.left() + inset;
    let right = area.right() - inset;
    let pointer = resp
        .interact_pointer_pos()
        .map(|pos| ((pos.x - left) / (right - left)).clamp(0.0, 1.0));
    let is_seek = id == "Seek";
    let groove = Rect::from_center_size(area.center(), Vec2::new(area.width(), s(4.4)));
    p.rect_filled(groove, s(0.8), Color32::from_rgb(5, 6, 10));
    p.rect_stroke(
        groove,
        s(0.8),
        Stroke::new(1.0_f32, Color32::from_rgb(2, 2, 4)),
        StrokeKind::Inside,
    );
    let frac = if resp.dragged() {
        pointer.unwrap_or(value)
    } else {
        value
    };
    if frac > 0.0 {
        let fill_rect = Rect::from_min_size(
            Pos2::new(groove.left() + 1.0, groove.top() + 1.0),
            Vec2::new((groove.width() - 2.0) * frac, groove.height() - 2.0),
        );
        p.rect_filled(fill_rect, 0, fill);
        p.line_segment(
            [fill_rect.left_top(), fill_rect.right_top()],
            Stroke::new(1.0_f32, paint::lerp_color(fill, Color32::WHITE, 0.35)),
        );
    }
    let thumb = Rect::from_center_size(
        Pos2::new(egui::lerp(left..=right, frac), groove.center().y),
        Vec2::new(s(7.5), s(9.5)),
    );
    paint::gradient(p, thumb, SILVER_TOP, SILVER_BOTTOM);
    p.rect_stroke(
        thumb,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(14, 15, 21)),
        StrokeKind::Inside,
    );
    for i in 1..3 {
        let x = thumb.left() + thumb.width() * i as f32 / 3.0;
        p.line_segment(
            [
                Pos2::new(x, thumb.top() + 2.0),
                Pos2::new(x, thumb.bottom() - 2.0),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(104, 114, 128)),
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if resp.clicked() || resp.drag_stopped() || (resp.dragged() && !is_seek) {
        pointer
    } else {
        None
    }
}

fn mini_toggle(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    rect: Rect,
    id: &str,
    label: &str,
    on: bool,
) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let top = if resp.is_pointer_button_down_on() {
        Color32::from_rgb(150, 162, 172)
    } else if resp.hovered() {
        Color32::from_rgb(246, 253, 255)
    } else {
        SILVER_TOP
    };
    paint::gradient(p, rect, top, SILVER_BOTTOM);
    p.rect_stroke(
        rect,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(14, 15, 21)),
        StrokeKind::Inside,
    );
    if on {
        p.circle_filled(
            Pos2::new(rect.left() + s(2.6), rect.center().y),
            s(1.3),
            GREEN,
        );
    }
    p.text(
        Pos2::new(rect.center().x + s(1.8), rect.center().y),
        Align2::CENTER_CENTER,
        label,
        FontId::new(s(4.5), FontFamily::Proportional),
        DARK_TEXT,
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn skin_icon_button(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    rect: Rect,
    icon: &str,
    tip: &str,
) -> Response {
    let resp = classic_button(ui, p, rect, icon, None, false, true);
    let center = rect.center();
    let color = DARK_TEXT;
    match icon {
        "prev" => draw_prev(p, center, color),
        "play" => draw_play(p, center, color),
        "pause" => draw_pause(p, center, color),
        "stop" => draw_stop(p, center, color),
        "next" => draw_next(p, center, color),
        _ => draw_eject(p, center, color),
    }
    resp.on_hover_text(tip)
}

fn eq_fader(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    o: Pos2,
    x: f32,
    range: std::ops::RangeInclusive<f32>,
    value_db: f32,
    id: &str,
) -> Option<f32> {
    let top = *range.start();
    let height = range.end() - top;
    let area = base_rect(o, x - 7.0, top - 4.0, 14.0, height + 8.0);
    let resp = ui.interact(area, ui.id().with(id), Sense::click_and_drag());
    let rail = base_rect(o, x - 1.6, top, 3.2, height);
    p.rect_filled(rail, 0, Color32::from_rgb(16, 14, 12));
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rail.left() + 1.0, rail.top() + 1.0),
            Vec2::new(rail.width() - 2.0, rail.height() - 2.0),
        ),
        0,
        Color32::from_rgb(238, 200, 42),
    );
    p.line_segment(
        [rail.left_top(), rail.left_bottom()],
        Stroke::new(1.0_f32, Color32::from_rgb(122, 96, 12)),
    );

    let center = top + height * 0.5;
    let db = value_db.clamp(-12.0, 12.0);
    let handle_y = center - (db / 12.0) * (height * 0.5);
    let handle = Rect::from_center_size(pos(o, x, handle_y), Vec2::new(s(11.0), s(8.0)));
    paint::gradient(p, handle, SILVER_TOP, SILVER_BOTTOM);
    p.rect_stroke(
        handle,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(16, 17, 24)),
        StrokeKind::Inside,
    );
    p.rect_filled(
        Rect::from_center_size(handle.center(), Vec2::new(s(4.0), s(4.0))),
        0,
        Color32::from_rgb(24, 30, 42),
    );

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if resp.double_clicked() {
        return Some(0.0);
    }
    if resp.clicked() || resp.dragged() {
        if let Some(pointer) = resp.interact_pointer_pos() {
            let relative = (pos(o, x, center).y - pointer.y) / (s(height) * 0.5);
            return Some((relative * 12.0).clamp(-12.0, 12.0));
        }
    }
    None
}

fn draw_eq_curve(p: &egui::Painter, o: Pos2, y: f32, gains: &[f32; 10]) {
    let left = 61.0;
    let right = 202.0;
    let center = y + 24.0;
    let mut points = Vec::with_capacity(10);
    for (i, gain) in gains.iter().enumerate() {
        let x = egui::lerp(left..=right, i as f32 / 9.0);
        let yy = center - (gain.clamp(-12.0, 12.0) / 12.0) * 6.0;
        points.push(pos(o, x, yy));
    }
    p.line_segment(
        [pos(o, left, center), pos(o, right, center)],
        Stroke::new(1.0_f32, Color32::from_rgb(84, 74, 22)),
    );
    for pair in points.windows(2) {
        p.line_segment([pair[0], pair[1]], Stroke::new(1.4_f32, GOLD));
    }
    for i in 0..10 {
        let x = egui::lerp(left..=right, i as f32 / 9.0);
        p.line_segment(
            [pos(o, x, y + 17.0), pos(o, x, y + 31.0)],
            Stroke::new(1.0_f32, Color32::from_rgb(96, 100, 118)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn dashed_line(
    p: &egui::Painter,
    o: Pos2,
    x0: f32,
    x1: f32,
    y: f32,
    color: Color32,
    dash: f32,
    gap: f32,
    skip_until: f32,
) {
    let mut x = x0;
    while x < x1 {
        if x > skip_until {
            let end = (x + dash).min(x1);
            p.line_segment([pos(o, x, y), pos(o, end, y)], Stroke::new(1.0_f32, color));
        }
        x += dash + gap;
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> eframe::Result<()> {
    if std::env::args_os().len() == 2
        && std::env::args_os()
            .nth(1)
            .is_some_and(|argument| argument == "--version")
    {
        println!("Waveamp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let (shot_path, files) = launch_paths();
    let screenshot = shot_path.is_some();

    let viewport = egui::ViewportBuilder::default()
        .with_title("Waveamp")
        .with_inner_size(STARTUP_SIZE)
        .with_min_inner_size(MIN_PLAYER_SIZE)
        .with_fullscreen(false)
        .with_maximized(false)
        .with_resizable(true)
        .with_decorations(true)
        .with_active(!screenshot);

    #[cfg(target_os = "windows")]
    let viewport = if screenshot {
        viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom)
    } else {
        viewport
    };

    let native_options = eframe::NativeOptions {
        viewport,
        centered: !screenshot,
        #[cfg(target_os = "linux")]
        window_builder: Some(Box::new(|viewport| {
            // Matching bounds give tiling compositors a compact window to place on first map.
            // The first few frames release the bounds so the window can be resized normally.
            let size = viewport.inner_size.unwrap_or(STARTUP_SIZE);
            viewport.with_min_inner_size(size).with_max_inner_size(size)
        })),
        #[cfg(target_os = "macos")]
        event_loop_builder: if screenshot {
            Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }))
        } else {
            None
        },
        ..Default::default()
    };

    eframe::run_native(
        "Waveamp",
        native_options,
        Box::new(move |cc| {
            let mut app = WaveApp::new(&cc.egui_ctx, shot_path);
            app.add_paths(files);
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_panels_span_the_viewport_at_every_aspect_ratio() {
        for view in [
            Vec2::new(460.0, 800.0),
            Vec2::new(615.0, 707.0),
            Vec2::new(1286.0, 1013.0),
            Vec2::new(900.0, 480.0),
        ] {
            let (scale, split) = stack_scale(view, true);
            let panels = if split { 2.0 * BW + GAP } else { BW };
            assert!((panels * scale - view.x).abs() < 0.01);
            assert_eq!(split, view.x > view.y);
        }
    }

    #[test]
    fn equalizer_handles_follow_the_pointer_after_resizing() {
        let ctx = egui::Context::default();
        let mut app = WaveApp::new(&ctx, None);
        let input = |scale: f32, time, events| egui::RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(BW, DEFAULT_HEIGHT) * scale,
            )),
            events,
            ..Default::default()
        };
        for (time, scale, offset, expected) in [(1.0, 1.5, 13.5, 6.0), (2.0, 2.5, 40.5, -6.0)] {
            let _ = ctx.run(input(scale, time, vec![]), |ctx| app.draw(ctx));
            let pointer = Pos2::new(BAND_X[0], MAIN_H + GAP + 36.0 + offset) * scale;
            for pressed in [true, false] {
                let events = vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ];
                let _ = ctx.run(
                    input(scale, time + if pressed { 0.1 } else { 0.2 }, events),
                    |ctx| app.draw(ctx),
                );
            }
            assert!(
                (app.gains[0] - expected).abs() < 0.05,
                "at {scale}: {:?}",
                app.gains
            );
        }
    }
}
