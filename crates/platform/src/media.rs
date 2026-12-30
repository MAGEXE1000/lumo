//! What is playing, from whichever app plays it.
use crate::image::{self, Pixels};
use crate::Post;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Instant;
use windows::core::*;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::*;
use windows::Media::MediaPlaybackType;
use windows::Storage::Streams::*;

type Session = GlobalSystemMediaTransportControlsSession;
type Manager = GlobalSystemMediaTransportControlsSessionManager;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaKind {
    #[default]
    Unknown,
    Music,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: String,
    pub label: String,
    pub title: String,
    pub artist: String,
    pub kind: MediaKind,
    pub playing: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    /// Seconds at the moment `at`.
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// How many apps offer something to play.
    pub sources: usize,
    pub kind: MediaKind,
    pub source_list: Vec<SourceInfo>,
}
impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 {
            p.min(self.duration)
        } else {
            p
        }
    }

    pub fn is_video(&self) -> bool {
        self.kind == MediaKind::Video
    }
}
impl PartialEq for Track {
    fn eq(&self, o: &Self) -> bool {
        let same_cover = match (&self.cover, &o.cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        same_cover
            && (&self.app, &self.title, &self.artist, self.playing, self.duration, self.can_next, self.can_prev, self.can_seek, self.sources, self.kind, &self.source_list)
                == (&o.app, &o.title, &o.artist, o.playing, o.duration, o.can_next, o.can_prev, o.can_seek, o.sources, o.kind, &o.source_list)
            && (self.now() - o.now()).abs() < 1.5
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// Sessions came or went; look again.
    Sessions,
    /// Something about the current one changed.
    Changed,
    /// Title or cover changed.
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    /// Follow the next app that has something to play (alias of `NextSource`).
    Other,
    /// Cycle forward to the next active SMTC session.
    NextSource,
    /// Cycle backward to the previous active SMTC session.
    PrevSource,
    /// Switch directly to the SMTC session matching this app ID / stem.
    SelectSource(String),
    Players,
    Preview(u64, Button),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

/// Window previews need only the transport state, even for players that are not current.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

struct Transport {
    key: u64,
    app: String,
    session: Session,
    token: i64,
}
impl Transport {
    fn new(key: u64, session: Session, tx: &Sender<Cmd>) -> Result<Self> {
        let app = session.SourceAppUserModelId()?.to_string();
        let tx = tx.clone();
        let token = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Players);
            Ok(())
        }))?;
        Ok(Self { key, app, session, token })
    }

    fn state(&self) -> Result<Player> {
        let info = self.session.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        Ok(Player {
            key: self.key,
            app: self.app.clone(),
            playing,
            can_play_pause: c.IsPlayPauseToggleEnabled()? || if playing { c.IsPauseEnabled()? } else { c.IsPlayEnabled()? },
            can_prev: c.IsPreviousEnabled()?,
            can_next: c.IsNextEnabled()?,
        })
    }

    fn press(&self, button: Button) -> Result<()> {
        let s = &self.session;
        let info = s.GetPlaybackInfo()?;
        let c = info.Controls()?;
        let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        match button {
            Button::Previous if c.IsPreviousEnabled()? => {
                s.TrySkipPreviousAsync()?;
            }
            Button::Next if c.IsNextEnabled()? => {
                s.TrySkipNextAsync()?;
            }
            Button::Pause if playing && c.IsPauseEnabled()? => {
                s.TryPauseAsync()?;
            }
            Button::Play if !playing && c.IsPlayEnabled()? => {
                s.TryPlayAsync()?;
            }
            Button::Play | Button::Pause if playing == (button == Button::Pause) && c.IsPlayPauseToggleEnabled()? => {
                s.TryTogglePlayPauseAsync()?;
            }
            _ => {}
        }
        Ok(())
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.token);
    }
}

const TICKS: f64 = 1e7;

fn cover(r: &IRandomAccessStreamReference) -> Option<Pixels> {
    let s = r.OpenReadAsync().ok()?.join().ok()?;
    let n = s.Size().ok()?;
    if n == 0 || n > 10_000_000 {
        return None;
    }
    let rd = DataReader::CreateDataReader(&s.GetInputStreamAt(0).ok()?).ok()?;
    rd.LoadAsync(n as u32).ok()?.join().ok()?;
    let mut b = vec![0u8; n as usize];
    rd.ReadBytes(&mut b).ok()?;
    image::decode(&b, 256).ok()
}

fn playback_kind(info: &GlobalSystemMediaTransportControlsSessionPlaybackInfo) -> Option<MediaKind> {
    let kind = info.PlaybackType().ok()?.Value().ok()?;
    match kind {
        MediaPlaybackType::Video => Some(MediaKind::Video),
        MediaPlaybackType::Music => Some(MediaKind::Music),
        _ => None,
    }
}

fn is_music_only_app(app_id: &str) -> bool {
    let low = app_id.to_ascii_lowercase();
    let stem = crate::apps::exe_stem(app_id);
    const MUSIC_APPS: &[&str] = &[
        "spotify",
        "applemusic",
        "apple music",
        "itunes",
        "foobar",
        "sona",
        "tidal",
        "deezer",
        "amazonmusic",
        "amazon music",
        "musicbee",
        "aimp",
        "winamp",
        "dopamine",
        "audacious",
        "cider",
        "qobuz",
        "soundcloud",
        "bandcamp",
        "zunemusic",
        "ytmusic",
        "youtube music",
        "youtubemusic",
        "th-ch.youtube-music",
    ];
    MUSIC_APPS.iter().any(|k| low.contains(k) || stem == *k)
}

fn is_dedicated_video_app(app_id: &str) -> bool {
    let low = app_id.to_ascii_lowercase();
    let stem = crate::apps::exe_stem(app_id);
    const VIDEO_APPS: &[&str] = &[
        "vlc",
        "mpv",
        "potplayer",
        "mpc-hc",
        "mpc-be",
        "kmplayer",
        "kodi",
        "plex",
        "jellyfin",
        "stremio",
        "netflix",
        "primevideo",
        "disneyplus",
        "crunchyroll",
        "zunevideo",
        "movies & tv",
    ];
    VIDEO_APPS.iter().any(|k| low.contains(k) || stem == *k)
}

fn is_browser_app(app_id: &str) -> bool {
    let low = app_id.to_ascii_lowercase();
    let stem = crate::apps::exe_stem(app_id);
    matches!(
        stem.as_str(),
        "brave" | "chrome" | "msedge" | "firefox" | "opera" | "vivaldi" | "zen" | "waterfox" | "librewolf" | "arc" | "thorium" | "floorp" | "chromium"
    ) || low.contains("brave")
        || low.contains("chrome")
        || low.contains("msedge")
        || low.contains("microsoftedge")
        || low.contains("firefox")
        || low.contains("308046b0af4a39cb")
}

fn is_music_web_title(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    ["youtube music", "music.youtube", "spotify", "soundcloud", "apple music", "tidal", "deezer", "bandcamp", "pandora"]
        .iter()
        .any(|k| low.contains(k))
}

fn has_video_keywords(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    [
        "youtube",
        "youtu.be",
        "twitch",
        "twimg",
        "vimeo",
        "netflix",
        "kick.com",
        " - kick",
        "tiktok",
        "bilibili",
        "crunchyroll",
        "prime video",
        "disney+",
        "rumble",
        "dailymotion",
        " / x",
        " on x:",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn cover_looks_widescreen_video(cover: Option<&Pixels>) -> bool {
    let Some(p) = cover else { return false };
    if p.w == 0 || p.h == 0 {
        return false;
    }
    let ratio = p.w as f32 / p.h as f32;
    if ratio >= 1.50 {
        return true;
    }
    // YouTube's classic 4:3 hqdefault.jpg (480x360) has solid black letterbox bars top and bottom.
    if ratio >= 1.25 && p.h >= 24 {
        let band = (p.h / 10).max(2) as usize;
        let stride = (p.w * 4) as usize;
        let is_black_row = |y: usize| {
            let row = &p.bgra[y * stride..(y + 1) * stride];
            row.as_chunks::<4>().0.iter().step_by(4).all(|px| px[0] < 14 && px[1] < 14 && px[2] < 14)
        };
        if (0..band).all(is_black_row) && (p.h as usize - band..p.h as usize).all(is_black_row) {
            return true;
        }
    }
    false
}

/// Classify an SMTC session into [`MediaKind::Music`], [`MediaKind::Video`], or [`MediaKind::Unknown`].
/// Dedicated music players (Spotify, Apple Music, Sona, Foobar, etc.) are NEVER classified as video.
pub fn classify_media_kind(playback_type: Option<MediaKind>, app_id: &str, title: &str, artist: &str) -> MediaKind {
    classify_media_kind_with_window(playback_type, app_id, title, artist, None, false)
}

pub fn classify_media_kind_with_window(
    playback_type: Option<MediaKind>,
    app_id: &str,
    title: &str,
    artist: &str,
    window_title: Option<&str>,
    cover_widescreen: bool,
) -> MediaKind {
    // Dedicated music apps must NEVER be treated as video.
    if is_music_only_app(app_id) {
        return MediaKind::Music;
    }
    // Browser music web apps (YouTube Music, Spotify Web, SoundCloud, etc.) stay Music.
    if is_music_web_title(title) || is_music_web_title(artist) || window_title.is_some_and(is_music_web_title) {
        return MediaKind::Music;
    }
    if playback_type == Some(MediaKind::Video) || is_dedicated_video_app(app_id) {
        return MediaKind::Video;
    }
    if has_video_keywords(title) || has_video_keywords(artist) || window_title.is_some_and(has_video_keywords) {
        return MediaKind::Video;
    }
    if is_browser_app(app_id) && cover_widescreen {
        return MediaKind::Video;
    }
    playback_type.unwrap_or(MediaKind::Unknown)
}

/// Clean human-readable label for an SMTC `SourceAppUserModelId`.
pub fn source_label(app_id: &str) -> String {
    let low = app_id.trim().to_ascii_lowercase();
    if low.contains("bravenightly") || low.contains("brave.nightly") {
        return "Brave Nightly".into();
    }
    if low.contains("brave") {
        return "Brave".into();
    }
    if low.contains("msedge") || low.contains("microsoftedge") {
        return "Edge".into();
    }
    if low.contains("chrome") {
        return "Chrome".into();
    }
    if low.contains("308046b0af4a39cb") || low.contains("firefox") {
        return "Firefox".into();
    }
    if low.contains("spotify") {
        return "Spotify".into();
    }
    if low.contains("applemusic") || low.contains("apple music") {
        return "Apple Music".into();
    }
    if low.contains("sona") {
        return "Sona".into();
    }
    if low.contains("foobar") {
        return "foobar2000".into();
    }
    if low.contains("vlc") {
        return "VLC".into();
    }
    if low.contains("mpv") {
        return "mpv".into();
    }
    if low.contains("potplayer") {
        return "PotPlayer".into();
    }
    let friendly = crate::apps::sender_name(app_id);
    if !friendly.is_empty() {
        return friendly;
    }
    crate::apps::exe_stem(app_id)
}

struct Watch {
    session: Session,
    tokens: [i64; 3],
}
impl Watch {
    fn new(session: Session, tx: &Sender<Cmd>) -> Result<Watch> {
        let send = |c: Cmd| {
            let tx = tx.clone();
            move || {
                let _ = tx.send(c.clone());
                Ok(())
            }
        };
        let (a, b, c) = (send(Cmd::Song), send(Cmd::Changed), send(Cmd::Changed));
        let tokens = [
            session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| a()))?,
            session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| b()))?,
            session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| c()))?,
        ];
        Ok(Watch { session, tokens })
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens[0]);
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens[1]);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[2]);
    }
}

/// Monotonic playback-clock anchor per track so SMTC players (Spotify, Chromium/Brave, etc.)
/// that leave `LastUpdatedTime == 0` or emit unchanged `Position` ticks never freeze or snap
/// `Track::now()` backwards while synced lyrics are advancing in real time.
#[derive(Clone, Debug)]
struct ClockAnchor {
    track_key: (String, String, String),
    raw_pos_ticks: i64,
    raw_stamp_ticks: i64,
    playing: bool,
    anchor_pos: f64,
    anchor_at: Instant,
}

impl ClockAnchor {
    #[allow(clippy::too_many_arguments)]
    fn resolve(
        prev: Option<&ClockAnchor>,
        track_key: (String, String, String),
        raw_pos_ticks: i64,
        start_ticks: i64,
        raw_stamp_ticks: i64,
        duration: f64,
        playing: bool,
        now_unix: f64,
        now_inst: Instant,
        explicit_seek: Option<f64>,
    ) -> (ClockAnchor, f64, Instant) {
        let clamp = |p: f64| {
            let p = p.max(0.0);
            if duration > 0.0 { p.min(duration) } else { p }
        };
        if let Some(seek_pos) = explicit_seek {
            let p = clamp(seek_pos);
            let a = ClockAnchor { track_key, raw_pos_ticks, raw_stamp_ticks, playing, anchor_pos: p, anchor_at: now_inst };
            return (a, p, now_inst);
        }

        let stamp_unix = raw_stamp_ticks as f64 / TICKS - 11_644_473_600.0;
        let has_valid_stamp = stamp_unix > 1e9;
        let age = if playing && has_valid_stamp {
            (now_unix - stamp_unix).clamp(0.0, 6.0 * 3600.0)
        } else {
            0.0
        };
        let computed = clamp((raw_pos_ticks - start_ticks) as f64 / TICKS + age);

        if let Some(p) = prev {
            if p.track_key == track_key {
                let expected = clamp(p.anchor_pos + if p.playing { now_inst.saturating_duration_since(p.anchor_at).as_secs_f64() } else { 0.0 });
                // Case 1: Still playing and SMTC handed back the EXACT same raw position & timestamp
                // (e.g. Spotify/Chromium leaves LastUpdatedTime==0 or fires redundant PlaybackInfoChanged):
                // keep our monotonic local clock running instead of snapping backwards!
                if playing && p.playing && raw_pos_ticks == p.raw_pos_ticks && raw_stamp_ticks == p.raw_stamp_ticks {
                    return (p.clone(), p.anchor_pos, p.anchor_at);
                }
                // Case 2: Just paused — freeze cleanly at our monotonic position if SMTC's raw position is stale.
                if !playing && p.playing && raw_pos_ticks == p.raw_pos_ticks && !has_valid_stamp {
                    let a = ClockAnchor { track_key, raw_pos_ticks, raw_stamp_ticks, playing: false, anchor_pos: expected, anchor_at: now_inst };
                    return (a, expected, now_inst);
                }
                // Case 3: Resumed from pause with unchanged stale raw position (stamp==0) -> resume smoothly from paused pos!
                if playing && !p.playing && raw_pos_ticks == p.raw_pos_ticks && !has_valid_stamp {
                    let a = ClockAnchor { track_key, raw_pos_ticks, raw_stamp_ticks, playing: true, anchor_pos: p.anchor_pos, anchor_at: now_inst };
                    return (a, p.anchor_pos, now_inst);
                }
                // Case 4: Both playing and SMTC updated, but computed position agrees closely with our local clock (< 1.2s)
                // -> keep existing anchor to avoid micro-jitter in synced lyrics.
                if playing && p.playing && (computed - expected).abs() < 1.2 {
                    let mut next = p.clone();
                    next.raw_pos_ticks = raw_pos_ticks;
                    next.raw_stamp_ticks = raw_stamp_ticks;
                    return (next, p.anchor_pos, p.anchor_at);
                }
            }
        }

        let a = ClockAnchor { track_key, raw_pos_ticks, raw_stamp_ticks, playing, anchor_pos: computed, anchor_at: now_inst };
        (a, computed, now_inst)
    }
}

fn read(
    s: &Session,
    song: &(String, String, Option<Arc<Pixels>>),
    win_title: Option<&str>,
    source_list: Vec<SourceInfo>,
    clock: &mut Option<ClockAnchor>,
    explicit_seek: Option<f64>,
) -> Result<Track> {
    let i = s.GetPlaybackInfo()?;
    let c = i.Controls()?;
    let t = s.GetTimelineProperties()?;
    let app = s.SourceAppUserModelId()?.to_string();
    let playing = i.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let start_ticks = t.StartTime()?.Duration;
    let end_ticks = t.EndTime()?.Duration;
    let raw_pos_ticks = t.Position()?.Duration;
    let raw_stamp_ticks = t.LastUpdatedTime()?.UniversalTime;
    let end = ((end_ticks - start_ticks) as f64 / TICKS).max(0.0);
    let now_unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let now_inst = Instant::now();
    let key = (app.clone(), song.0.clone(), song.1.clone());
    let (next_anchor, pos, at) = ClockAnchor::resolve(
        clock.as_ref(),
        key,
        raw_pos_ticks,
        start_ticks,
        raw_stamp_ticks,
        end,
        playing,
        now_unix,
        now_inst,
        explicit_seek,
    );
    *clock = Some(next_anchor);
    let ptype = playback_kind(&i);
    let widescreen = cover_looks_widescreen_video(song.2.as_deref());
    let kind = classify_media_kind_with_window(ptype, &app, &song.0, &song.1, win_title, widescreen);
    let sources = source_list.len().max(1);
    Ok(Track {
        app,
        title: song.0.clone(),
        artist: song.1.clone(),
        cover: song.2.clone(),
        playing,
        position: pos,
        duration: end,
        at,
        can_next: c.IsNextEnabled()?,
        can_prev: c.IsPreviousEnabled()?,
        can_seek: c.IsPlaybackPositionEnabled()? && end > 0.0,
        sources,
        kind,
        source_list,
    })
}

fn seek_session(s: &Session, secs: f64) -> Result<()> {
    if !secs.is_finite() {
        return Ok(());
    }
    let (start_ticks, end_ticks) = s
        .GetTimelineProperties()
        .ok()
        .and_then(|t| Some((t.StartTime().ok()?.Duration, t.EndTime().ok()?.Duration)))
        .unwrap_or((0, 0));
    let mut target = start_ticks + (secs.max(0.0) * TICKS).round() as i64;
    if end_ticks > start_ticks {
        target = target.clamp(start_ticks, end_ticks);
    }
    let _ = s.TryChangePlaybackPositionAsync(target)?;
    Ok(())
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("media", move || {
        let Ok(m) = Manager::RequestAsync().and_then(|a| a.join()) else { return };
        let send = own.clone();
        let _ = m.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let send = own.clone();
        let _ = m.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = send.send(Cmd::Sessions);
            Ok(())
        }));
        let mut watch: Option<Watch> = None;
        let mut picked: Option<String> = None;
        let mut song = (String::new(), String::new(), None);
        let mut win_title: Option<String> = None;
        let mut session_meta: HashMap<String, (String, String)> = HashMap::new();
        let mut clock: Option<ClockAnchor> = None;
        let mut last: Option<Track> = None;
        let mut cmd = Cmd::Sessions;
        let mut transports = Vec::new();
        let mut players = Vec::new();
        let mut sequence = 0;
        let mut all: Vec<Session> = vec![];
        loop {
            let name = |s: &Session| s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
            if cmd == Cmd::Sessions {
                all = m.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
                // A stale preview click must never control a replacement session.
                transports = all
                    .iter()
                    .filter_map(|s| {
                        sequence += 1;
                        Transport::new(sequence, s.clone(), &own).ok()
                    })
                    .collect();
                let live_ids: std::collections::HashSet<String> = all.iter().map(name).collect();
                session_meta.retain(|k, _| live_ids.contains(k));
                for s in &all {
                    let id = name(s);
                    if !id.is_empty() && !session_meta.contains_key(&id) {
                        if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                            let t = p.Title().map(|t| t.to_string()).unwrap_or_default();
                            let a = p.Artist().map(|t| t.to_string()).unwrap_or_default();
                            session_meta.insert(id, (t, a));
                        }
                    }
                }
            }
            if let Cmd::Preview(key, button) = cmd {
                if let Some(p) = transports.iter().find(|p| p.key == key) {
                    let _ = p.press(button);
                }
            }
            if matches!(cmd, Cmd::Sessions | Cmd::Players) {
                let next: Vec<_> = transports.iter().filter_map(|p| p.state().ok()).collect();
                if players != next {
                    players = next;
                    post_players(players.clone());
                }
            }
            match &cmd {
                Cmd::Other | Cmd::NextSource if all.len() > 1 => {
                    let at = watch.as_ref().and_then(|w| all.iter().position(|s| name(s) == name(&w.session))).unwrap_or(0);
                    picked = Some(name(&all[(at + 1) % all.len()]));
                }
                Cmd::PrevSource if all.len() > 1 => {
                    let at = watch.as_ref().and_then(|w| all.iter().position(|s| name(s) == name(&w.session))).unwrap_or(0);
                    picked = Some(name(&all[(at + all.len() - 1) % all.len()]));
                }
                Cmd::SelectSource(target) if !all.is_empty() => {
                    let target_alias = crate::wins::canonical_media_alias(target);
                    if let Some(found) = all.iter().find(|s| {
                        let id = name(s);
                        id.eq_ignore_ascii_case(target)
                            || (!target_alias.is_empty() && crate::wins::canonical_media_alias(&id) == target_alias)
                    }) {
                        picked = Some(name(found));
                    }
                }
                _ => {}
            }
            let switching = matches!(cmd, Cmd::Sessions | Cmd::Other | Cmd::NextSource | Cmd::PrevSource | Cmd::SelectSource(_));
            if switching || watch.is_none() {
                let chosen = picked
                    .as_ref()
                    .and_then(|p| all.iter().find(|s| name(s) == *p).cloned())
                    .or_else(|| m.GetCurrentSession().ok());
                let same = matches!((&watch, &chosen), (Some(w), Some(c)) if w.session == *c);
                if !same {
                    watch = chosen.and_then(|c| Watch::new(c, &own).ok());
                    cmd = Cmd::Song;
                }
            }
            let mut explicit_seek: Option<f64> = None;
            if let Some(w) = &watch {
                let s = &w.session;
                let _ = match cmd {
                    Cmd::Toggle => s.TryTogglePlayPauseAsync().map(|_| ()),
                    Cmd::Next => s.TrySkipNextAsync().map(|_| ()),
                    Cmd::Prev => s.TrySkipPreviousAsync().map(|_| ()),
                    Cmd::Seek(t) => {
                        explicit_seek = Some(t);
                        seek_session(s, t)
                    }
                    _ => Ok(()),
                };
                if cmd == Cmd::Song {
                    if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                        let title = p.Title().map(|t| t.to_string()).unwrap_or_default();
                        let artist = p.Artist().map(|t| t.to_string()).unwrap_or_default();
                        let new = p.Thumbnail().ok().and_then(|t| cover(&t));
                        // Keep the same picture object when nothing changed, so nothing is redrawn.
                        let keep = song.0 == title && song.1 == artist && song.2.as_deref() == new.as_ref();
                        if !keep {
                            song = (title.clone(), artist.clone(), new.map(Arc::new));
                            clock = None;
                        }
                        let cur_id = name(s);
                        if !cur_id.is_empty() {
                            session_meta.insert(cur_id.clone(), (title.clone(), artist));
                            win_title = crate::wins::matching_browser_window_title(&cur_id, &title);
                        }
                    }
                }
            } else {
                song = Default::default();
                win_title = None;
                clock = None;
            }
            let watched_id = watch.as_ref().map(|w| name(&w.session)).unwrap_or_default();
            let source_list: Vec<SourceInfo> = all
                .iter()
                .map(|s| {
                    let id = name(s);
                    let info = s.GetPlaybackInfo().ok();
                    let playing = info
                        .as_ref()
                        .and_then(|i| i.PlaybackStatus().ok())
                        .is_some_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
                    let ptype = info.as_ref().and_then(playback_kind);
                    let (t, a) = if id == watched_id {
                        (song.0.clone(), song.1.clone())
                    } else {
                        session_meta.get(&id).cloned().unwrap_or_default()
                    };
                    let wt = if id == watched_id { win_title.as_deref() } else { None };
                    let ws = id == watched_id && cover_looks_widescreen_video(song.2.as_deref());
                    let kind = classify_media_kind_with_window(ptype, &id, &t, &a, wt, ws);
                    SourceInfo { label: source_label(&id), id, title: t, artist: a, kind, playing }
                })
                .collect();
            let now = watch
                .as_ref()
                .and_then(|w| read(&w.session, &song, win_title.as_deref(), source_list, &mut clock, explicit_seek).ok())
                .filter(|t| !t.title.is_empty());
            if now != last {
                last = now.clone();
                post(now);
            }
            cmd = match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            };
            // Players announce every change several times over.
            while cmd == Cmd::Changed {
                match rx.try_recv() {
                    Ok(c) => cmd = c,
                    Err(_) => break,
                }
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kind_never_marks_dedicated_music_players_as_video() {
        for app in [
            "Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
            "Sona.exe",
            "foobar2000.exe",
            "Tidal.exe",
        ] {
            assert_eq!(classify_media_kind(Some(MediaKind::Video), app, "Official Music Video - YouTube", "Artist"), MediaKind::Music, "{app}");
            assert_eq!(classify_media_kind(Some(MediaKind::Music), app, "Track", "Artist"), MediaKind::Music, "{app}");
        }
    }

    #[test]
    fn media_kind_detects_videos_and_browser_video_tabs_while_keeping_web_music() {
        // Explicit SMTC MediaPlaybackType::Video
        assert_eq!(classify_media_kind(Some(MediaKind::Video), "BraveNightly", "Demo", "Channel"), MediaKind::Video);
        // Dedicated video players even when SMTC omits PlaybackType
        assert_eq!(classify_media_kind(None, "vlc.exe", "movie.mkv", ""), MediaKind::Video);
        assert_eq!(classify_media_kind(None, "mpv.exe", "clip.mp4", ""), MediaKind::Video);
        assert_eq!(classify_media_kind(None, "PotPlayerMini64.exe", "clip.mp4", ""), MediaKind::Video);
        // Chromium often hardcodes MediaPlaybackType::Music for YouTube; browser window title resolves it!
        assert_eq!(
            classify_media_kind_with_window(
                Some(MediaKind::Music),
                "BraveNightly",
                "I built a new windows theme in rust",
                "Dev",
                Some("I built a new windows theme in rust - YouTube - Brave"),
                false,
            ),
            MediaKind::Video
        );
        // YouTube Music and Spotify Web in a browser MUST stay Music even with a widescreen cover!
        assert_eq!(
            classify_media_kind_with_window(
                Some(MediaKind::Music),
                "BraveNightly",
                "Midnight City",
                "M83",
                Some("Midnight City - YouTube Music - Brave"),
                true,
            ),
            MediaKind::Music
        );
        assert_eq!(
            classify_media_kind_with_window(
                Some(MediaKind::Music),
                "Chrome",
                "Get Lucky",
                "Daft Punk",
                Some("Daft Punk - Get Lucky - Spotify - Google Chrome"),
                false,
            ),
            MediaKind::Music
        );
        // Browser Twitch / Netflix / TikTok / X video keywords
        assert_eq!(classify_media_kind(None, "MSEdge", "Live stream - Twitch", "Streamer"), MediaKind::Video);
        assert_eq!(classify_media_kind(None, "Chrome", "Clip", "Netflix"), MediaKind::Video);
        // Widescreen 16:9 browser cover tiebreaker
        assert_eq!(classify_media_kind_with_window(Some(MediaKind::Music), "BraveNightly", "Rust OS Dev", "Author", None, true), MediaKind::Video);
    }

    #[test]
    fn source_labels_clean_common_aumids() {
        assert_eq!(source_label("BraveNightly"), "Brave Nightly");
        assert_eq!(source_label("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(source_label("308046B0AF4A39CB"), "Firefox");
        assert_eq!(source_label("MSEdge"), "Edge");
    }

    #[test]
    fn clock_anchor_stays_monotonic_when_smtc_reports_stale_position_or_zero_timestamp() {
        let key = ("Spotify.exe".into(), "Get Lucky".into(), "Daft Punk".into());
        let t0 = Instant::now();
        let (a0, pos0, at0) = ClockAnchor::resolve(None, key.clone(), 10 * 10_000_000, 0, 0, 240.0, true, 1_750_000_000.0, t0, None);
        assert!((pos0 - 10.0).abs() < 1e-4 && at0 == t0);

        // 15 seconds later, Spotify emits a redundant PlaybackInfoChanged with the exact same stale raw position=10s & stamp=0:
        // anchor MUST remain (10.0, t0) so Track::now() reads ~25.0s instead of snapping back to 10.0s!
        let t1 = t0 + std::time::Duration::from_secs(15);
        let (a1, pos1, at1) = ClockAnchor::resolve(Some(&a0), key.clone(), 10 * 10_000_000, 0, 0, 240.0, true, 1_750_000_015.0, t1, None);
        assert_eq!(at1, t0);
        assert!((pos1 - 10.0).abs() < 1e-4);

        // Pausing with stale raw position freezes cleanly at ~25.0s (not 10.0s!).
        let (a2, pos2, _) = ClockAnchor::resolve(Some(&a1), key.clone(), 10 * 10_000_000, 0, 0, 240.0, false, 1_750_000_015.0, t1, None);
        assert!((pos2 - 25.0).abs() < 0.05);

        // Explicit seek jumps cleanly to 120.0s.
        let t2 = t1 + std::time::Duration::from_secs(2);
        let (_, pos3, at3) = ClockAnchor::resolve(Some(&a2), key, 10 * 10_000_000, 0, 0, 240.0, true, 1_750_000_017.0, t2, Some(120.0));
        assert!((pos3 - 120.0).abs() < 1e-4 && at3 == t2);
    }
}
