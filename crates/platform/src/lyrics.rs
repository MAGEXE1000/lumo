//! Live synced LRC lyrics fetcher backed by `lrclib.net` (zero API keys, zero extra crates).
//!
//! Features:
//! - Smart YouTube/streaming title & artist cleaner (`clean_query`)
//! - Full LRC parser supporting `[mm:ss.xx]`, `[mm:ss.xxx]`, `[m:ss]`, multi-timestamp lines,
//!   `[offset:ms]`, and inline enhanced `<mm:ss.xx>` stripping (`parse_lrc`)
//! - 3-tier `lrclib.net` lookup (`/api/get` -> `/api/search?track_name&artist_name` -> `/api/search?q`)
//! - Bounded 16-entry / `< 100 KB` LRU cache (including negative caching)
//! - Non-blocking `fetch_async` with generation cancellation so rapid skips never race
use crate::Post;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    /// Timestamp in seconds from track start.
    pub time: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub synced: Vec<LyricLine>,
    pub plain: Vec<String>,
    pub instrumental: bool,
}

impl Lyrics {
    pub fn is_synced(&self) -> bool {
        !self.synced.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.synced.is_empty() && self.plain.is_empty() && !self.instrumental
    }

    /// Index of the currently active synced lyric line for playback position `pos` (seconds),
    /// or `None` if no synced lyrics exist or playback has not reached the first line yet.
    pub fn active_line(&self, pos: f64) -> Option<usize> {
        if self.synced.is_empty() || !pos.is_finite() {
            return None;
        }
        let idx = self.synced.partition_point(|l| l.time <= pos);
        idx.checked_sub(1)
    }

    fn approx_bytes(&self) -> usize {
        let synced_bytes: usize = self.synced.iter().map(|l| l.text.len() + 24).sum();
        let plain_bytes: usize = self.plain.iter().map(|l| l.len() + 24).sum();
        synced_bytes + plain_bytes + 64
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LyricsResult {
    pub gen: u64,
    pub key: String,
    pub lyrics: Option<Lyrics>,
}

const CACHE_MAX_ENTRIES: usize = 16;
const CACHE_MAX_BYTES: usize = 96 * 1024;
const RESPONSE_LIMIT: usize = 512 * 1024;

struct CacheEntry {
    key: String,
    value: Option<Lyrics>,
    bytes: usize,
}

fn cache() -> &'static Mutex<VecDeque<CacheEntry>> {
    static CACHE: OnceLock<Mutex<VecDeque<CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(CACHE_MAX_ENTRIES)))
}

static LATEST_GEN: AtomicU64 = AtomicU64::new(0);

/// Normalized cache key shared across variations of the same track/artist.
pub fn cache_key(title: &str, artist: &str) -> String {
    let (t, a) = clean_query(title, artist);
    format!("{}||{}", norm_token(&a), norm_token(&t))
}

/// Look up cached lyrics without touching the network.
/// Returns `Some(None)` on a negative cache hit and `None` when not cached.
pub fn cached(title: &str, artist: &str) -> Option<Option<Lyrics>> {
    cache_get(&cache_key(title, artist))
}

/// Clear the in-memory lyrics LRU cache.
pub fn clear_cache() {
    if let Ok(mut guard) = cache().lock() {
        guard.clear();
    }
}

fn cache_get(key: &str) -> Option<Option<Lyrics>> {
    let mut guard = cache().lock().ok()?;
    let pos = guard.iter().position(|e| e.key == key)?;
    let entry = guard.remove(pos)?;
    let val = entry.value.clone();
    guard.push_back(entry);
    Some(val)
}

fn cache_put(key: String, value: Option<Lyrics>) {
    let bytes = key.len() + value.as_ref().map_or(32, Lyrics::approx_bytes);
    if bytes > CACHE_MAX_BYTES {
        return;
    }
    let Ok(mut guard) = cache().lock() else { return };
    if let Some(pos) = guard.iter().position(|e| e.key == key) {
        guard.remove(pos);
    }
    let mut total: usize = guard.iter().map(|e| e.bytes).sum();
    while guard.len() >= CACHE_MAX_ENTRIES || total + bytes > CACHE_MAX_BYTES {
        let Some(old) = guard.pop_front() else { break };
        total = total.saturating_sub(old.bytes);
    }
    guard.push_back(CacheEntry { key, value, bytes });
}

/// Clean noisy streaming/YouTube track title & artist metadata into `(clean_title, clean_artist)`.
///
/// Strips `(Official Video)`, `(Official Music Video)`, `(Official Audio)`, `(Lyrics)`,
/// `(Visualizer)`, `(Remastered ...)`, `(Explicit)`, `(Live ...)`, `[HD]`, `[4K]`, `[MV]`,
/// `feat.`/`ft.`, ` - Topic`, `VEVO`, and splits `"Artist - Title"` YouTube titles when needed.
pub fn clean_query(title: &str, artist: &str) -> (String, String) {
    let mut t = collapse_spaces(title);
    let mut a = clean_artist(artist);

    // Handle YouTube-style "Artist - Title" / "Artist – Title" / "Artist — Title" strings.
    if let Some((left, right)) = split_artist_title(&t) {
        let left_clean = clean_artist(left);
        if a.is_empty() || is_generic_channel(&a) {
            a = left_clean;
            t = right.trim().to_string();
        } else if same_loose(&a, &left_clean) {
            t = right.trim().to_string();
        }
    }

    t = strip_noise_brackets(&t);
    t = strip_trailing_noise(&t);
    t = trim_edge_punct(&t);
    a = strip_feat(&a);
    a = trim_edge_punct(&a);
    (collapse_spaces(&t), collapse_spaces(&a))
}

fn clean_artist(raw: &str) -> String {
    let mut s = collapse_spaces(raw);
    for suffix in [" - topic", " – topic", " — topic", " - official", " official", " vevo", " music"] {
        let low = s.to_ascii_lowercase();
        if low.ends_with(suffix) && s.len() > suffix.len() + 1 {
            s.truncate(s.len() - suffix.len());
            s = s.trim().to_string();
        }
    }
    // Handle camel-case VEVO channel names like "RickAstleyVEVO" -> "Rick Astley".
    if s.len() > 5 && s.ends_with("VEVO") {
        let base = &s[..s.len() - 4];
        s = split_camel(base);
    }
    strip_feat(&s)
}

fn split_camel(s: &str) -> String {
    if s.contains(' ') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for ch in s.chars() {
        if prev_lower && ch.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(ch);
        prev_lower = ch.is_ascii_lowercase();
    }
    out
}

fn is_generic_channel(artist: &str) -> bool {
    let low = artist.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "" | "youtube" | "vevo" | "various artists" | "unknown" | "unknown artist" | "lyrics" | "music" | "ncs" | "proximity" | "trap nation" | "mrsuicidesheep"
    ) || low.contains("lyrics")
        || low.contains("lyric ")
        || low.contains(" records")
        || low.contains(" nation")
        || low.contains(" music")
        || low.ends_with(" tv")
        || low.ends_with(" hd")
}

fn split_artist_title(s: &str) -> Option<(&str, &str)> {
    for sep in [" - ", " – ", " — ", " ― "] {
        if let Some((l, r)) = s.split_once(sep) {
            let (lt, rt) = (l.trim(), r.trim());
            if !lt.is_empty() && !rt.is_empty() {
                return Some((lt, rt));
            }
        }
    }
    None
}

fn same_loose(a: &str, b: &str) -> bool {
    let na = norm_token(a);
    let nb = norm_token(b);
    !na.is_empty() && (na == nb || na.contains(&nb) || nb.contains(&na))
}

fn norm_token(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn is_noise_tag(inner: &str) -> bool {
    let low = collapse_spaces(inner).to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    const NEEDLES: &[&str] = &[
        "official",
        "video",
        "lyric",
        "audio",
        "visualizer",
        "visualiser",
        "remaster",
        "explicit",
        "clean",
        "radio edit",
        "album version",
        "single version",
        "hd",
        "4k",
        "8k",
        "uhd",
        "hq",
        "mv",
        "m/v",
        "pv",
        "live",
        "acoustic",
        "performance",
        "full version",
        "extended",
        "bonus track",
        "deluxe",
        "anniversary",
        "dolby",
        "atmos",
        "mono",
        "stereo",
        "feat",
        "ft.",
        "ft ",
        "prod.",
        "prod ",
        "with ",
        "from ",
        "ost",
        "soundtrack",
        "color coded",
        "subtitul",
        "español",
        "english sub",
    ];
    if NEEDLES.iter().any(|k| low.contains(k)) {
        return true;
    }
    // Year-only tags like "(2011)" or "[1987]".
    low.len() == 4 && low.bytes().all(|b| b.is_ascii_digit())
}

fn strip_noise_brackets(s: &str) -> String {
    let mut cur = s.to_string();
    for _ in 0..6 {
        let mut changed = false;
        for (open, close) in [('(', ')'), ('[', ']'), ('【', '】')] {
            if let Some((before, inner, after)) = find_bracket_span(&cur, open, close) {
                if is_noise_tag(inner) {
                    cur = format!("{before} {after}");
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    collapse_spaces(&cur)
}

fn find_bracket_span(s: &str, open: char, close: char) -> Option<(&str, &str, &str)> {
    // Prefer rightmost noise bracket first so leading titles like "(I Can't Get No)" are evaluated cleanly.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for (idx, ch) in s.char_indices() {
        if ch == open {
            stack.push(idx);
        } else if ch == close {
            if let Some(start) = stack.pop() {
                spans.push((start, idx));
            }
        }
    }
    for (start, end) in spans.into_iter().rev() {
        let open_len = open.len_utf8();
        let close_len = close.len_utf8();
        let inner = &s[start + open_len..end];
        if is_noise_tag(inner) {
            return Some((&s[..start], inner, &s[end + close_len..]));
        }
    }
    None
}

fn strip_feat(s: &str) -> String {
    let low = s.to_ascii_lowercase();
    for marker in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " prod. by ", " prod by "] {
        if let Some(idx) = low.find(marker) {
            if idx > 0 {
                return s[..idx].trim().to_string();
            }
        }
    }
    s.to_string()
}

fn strip_trailing_noise(s: &str) -> String {
    let mut out = strip_feat(s);
    for sep in [" | ", " // ", " / Official"] {
        if let Some(idx) = out.to_ascii_lowercase().find(&sep.to_ascii_lowercase()) {
            if idx > 0 {
                out.truncate(idx);
            }
        }
    }
    // Strip unbracketed trailing " - Official Video", " - Remastered 2011", etc.
    for sep in [" - ", " – ", " — "] {
        if let Some((head, tail)) = out.rsplit_once(sep) {
            if !head.trim().is_empty() && is_noise_tag(tail) {
                out = head.trim().to_string();
            }
        }
    }
    out
}

fn trim_edge_punct(s: &str) -> String {
    s.trim().trim_matches(|c: char| matches!(c, '-' | '–' | '—' | '|' | '/' | ':' | '·')).trim().to_string()
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse an LRC synced lyrics string into chronologically sorted [`LyricLine`] entries.
///
/// Supports `[mm:ss.xx]`, `[mm:ss.xxx]`, `[m:ss]`, `[hh:mm:ss.xx]`, multiple timestamps per line
/// (`[00:31.48][01:45.10] Chorus`), `[offset:ms]` metadata shifts, and strips inline enhanced-LRC
/// word timings (`<00:12.34>`).
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut offset_secs = 0.0f64;
    let mut raw_entries: Vec<(f64, String)> = Vec::new();

    for line in lrc.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Check metadata tags like [offset:500], [ar:...], [ti:...].
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some((tag, val)) = inner.split_once(':') {
                if tag.trim().eq_ignore_ascii_case("offset") {
                    if let Ok(ms) = val.trim().parse::<f64>() {
                        if ms.is_finite() {
                            offset_secs = ms / 1000.0;
                        }
                    }
                    continue;
                }
                // Pure metadata line with no lyric text.
                if tag.trim().chars().all(|c| c.is_ascii_alphabetic()) {
                    continue;
                }
            }
        }

        let mut rest = trimmed;
        let mut times: Vec<f64> = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else { break };
            let tag = &after_open[..close];
            if let Some(secs) = parse_lrc_timestamp(tag) {
                times.push(secs);
                rest = &after_open[close + 1..];
            } else {
                break;
            }
        }
        if times.is_empty() {
            continue;
        }
        let cleaned_text = strip_inline_lrc_tags(rest).trim().to_string();
        if cleaned_text.is_empty() {
            continue;
        }
        for t in times {
            raw_entries.push((t, cleaned_text.clone()));
        }
    }

    let mut out: Vec<LyricLine> = raw_entries
        .into_iter()
        .map(|(t, text)| LyricLine {
            // Standard LRC [offset:+ms] shifts lyrics earlier; [offset:-ms] delays them.
            time: (t - offset_secs).max(0.0),
            text,
        })
        .collect();

    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out.dedup_by(|a, b| (a.time - b.time).abs() < 0.005 && a.text == b.text);
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let s = tag.trim();
    let mut parts = s.split(':');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next();
    if parts.next().is_some() {
        return None;
    }
    match third {
        None => {
            let mins: f64 = first.parse().ok()?;
            let secs = parse_sec_fraction(second)?;
            if mins < 0.0 || secs < 0.0 || secs >= 60.0 {
                return None;
            }
            Some(mins * 60.0 + secs)
        }
        Some(sec_str) => {
            let hours: f64 = first.parse().ok()?;
            let mins: f64 = second.parse().ok()?;
            let secs = parse_sec_fraction(sec_str)?;
            if hours < 0.0 || mins < 0.0 || mins >= 60.0 || secs < 0.0 || secs >= 60.0 {
                return None;
            }
            Some(hours * 3600.0 + mins * 60.0 + secs)
        }
    }
}

fn parse_sec_fraction(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    // Accept both '.' and ':' (some LRC files use [mm:ss:xx] which hits the 3-part branch only if valid).
    if let Some((whole, frac)) = s.split_once('.') {
        if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) || frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let w: f64 = whole.parse().ok()?;
        let denom = 10f64.powi(frac.len().min(6) as i32);
        let f: f64 = frac[..frac.len().min(6)].parse().ok()?;
        Some(w + f / denom)
    } else {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    }
}

fn strip_inline_lrc_tags(s: &str) -> String {
    if !s.contains('<') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('>') {
            let tag = &after[..close];
            if parse_lrc_timestamp(tag).is_some() {
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push('<');
        rest = after;
    }
    out.push_str(rest);
    collapse_spaces(&out)
}

#[derive(Clone, Debug, Default)]
struct LrclibItem {
    track_name: String,
    artist_name: String,
    duration: f64,
    instrumental: bool,
    synced_lyrics: String,
    plain_lyrics: String,
}

impl LrclibItem {
    fn into_lyrics(self) -> Option<Lyrics> {
        let synced = parse_lrc(&self.synced_lyrics);
        let plain: Vec<String> = self
            .plain_lyrics
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        if synced.is_empty() && plain.is_empty() && !self.instrumental {
            return None;
        }
        Some(Lyrics { synced, plain, instrumental: self.instrumental })
    }
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
    }
    out
}

fn score_candidate(item: &LrclibItem, title: &str, artist: &str, duration: f64) -> i32 {
    let has_synced = !parse_lrc(&item.synced_lyrics).is_empty();
    let has_plain = !item.plain_lyrics.trim().is_empty();
    if !has_synced && !has_plain && !item.instrumental {
        return i32::MIN;
    }

    let q_title = norm_token(title);
    let q_artist = norm_token(artist);
    let i_title = norm_token(&item.track_name);
    let i_artist = norm_token(&item.artist_name);

    let mut title_score = 0;
    if !q_title.is_empty() && !i_title.is_empty() {
        if q_title == i_title {
            title_score = 45;
        } else if i_title.contains(&q_title) || q_title.contains(&i_title) {
            title_score = 26;
        } else {
            let overlap = word_overlap(title, &item.track_name);
            title_score = (overlap * 24.0).round() as i32;
        }
    }
    // Reject completely unrelated track titles.
    if !q_title.is_empty() && title_score < 10 {
        return i32::MIN;
    }

    let mut artist_score = 0;
    if !q_artist.is_empty() && !i_artist.is_empty() {
        if q_artist == i_artist {
            artist_score = 35;
        } else if i_artist.contains(&q_artist) || q_artist.contains(&i_artist) {
            artist_score = 22;
        } else {
            let overlap = word_overlap(artist, &item.artist_name);
            artist_score = (overlap * 18.0).round() as i32;
        }
    }

    let mut score = title_score + artist_score;
    if has_synced {
        score += 100;
    } else if has_plain {
        score += 30;
    } else if item.instrumental {
        score += 20;
    }

    if duration > 1.0 && item.duration > 1.0 {
        let diff = (duration - item.duration).abs();
        if diff <= 2.5 {
            score += 45;
        } else if diff <= 6.0 {
            score += 30;
        } else if diff <= 15.0 {
            score += 12;
        } else if diff > 35.0 {
            score -= 25;
        }
    }

    score
}

fn word_overlap(a: &str, b: &str) -> f32 {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 2)
            .map(|w| w.to_lowercase())
            .collect()
    };
    let wa = words(a);
    let wb = words(b);
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    let hits = wa.iter().filter(|w| wb.iter().any(|x| x == *w)).count();
    hits as f32 / wa.len().max(wb.len()) as f32
}

fn pick_best(items: Vec<LrclibItem>, title: &str, artist: &str, duration: f64) -> Option<Lyrics> {
    items
        .into_iter()
        .filter_map(|item| {
            let s = score_candidate(&item, title, artist, duration);
            (s >= 35).then_some((s, item))
        })
        .max_by_key(|(s, _)| *s)
        .and_then(|(_, item)| item.into_lyrics())
}

fn get_json(url: &str) -> Option<String> {
    let bytes = crate::web::fetch(url, RESPONSE_LIMIT, |_| {}).ok()?;
    String::from_utf8(bytes).ok()
}

/// Synchronously fetch synced (or plain/instrumental) lyrics from `lrclib.net` with 3-tier
/// fallback and bounded 16-entry LRU caching.
pub fn fetch_sync(title: &str, artist: &str, duration: f64) -> Option<Lyrics> {
    let key = cache_key(title, artist);
    if let Some(hit) = cache_get(&key) {
        return hit;
    }

    let (clean_title, clean_artist) = clean_query(title, artist);
    if clean_title.is_empty() {
        return None;
    }

    let mut fallback: Option<Lyrics> = None;

    // Tier 1: Exact /api/get lookup when artist + title are both present.
    if !clean_artist.is_empty() {
        let mut url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}",
            pct_encode(&clean_artist),
            pct_encode(&clean_title),
        );
        if duration > 1.0 && duration.is_finite() {
            url.push_str(&format!("&duration={}", duration.round() as u64));
        }
        if let Some(body) = get_json(&url) {
            if let Some(item) = parse_item_json(&body) {
                if let Some(lyr) = item.into_lyrics() {
                    if lyr.is_synced() || lyr.instrumental {
                        cache_put(key, Some(lyr.clone()));
                        return Some(lyr);
                    }
                    fallback = Some(lyr);
                }
            }
        }

        // Tier 2: Structured /api/search?track_name=...&artist_name=...
        let url2 = format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            pct_encode(&clean_title),
            pct_encode(&clean_artist),
        );
        if let Some(body) = get_json(&url2) {
            if let Some(best) = pick_best(parse_items_json(&body), &clean_title, &clean_artist, duration) {
                if best.is_synced() {
                    cache_put(key, Some(best.clone()));
                    return Some(best);
                }
                if fallback.is_none() {
                    fallback = Some(best);
                }
            }
        }
    }

    // Tier 3: Broad /api/search?q=... fallback (catches missing artist, remixes, featured credits).
    let q = if clean_artist.is_empty() {
        clean_title.clone()
    } else {
        format!("{clean_artist} {clean_title}")
    };
    let url3 = format!("https://lrclib.net/api/search?q={}", pct_encode(&q));
    if let Some(body) = get_json(&url3) {
        if let Some(best) = pick_best(parse_items_json(&body), &clean_title, &clean_artist, duration) {
            if best.is_synced() || fallback.is_none() {
                fallback = Some(best);
            }
        }
    }

    cache_put(key, fallback.clone());
    fallback
}

/// Asynchronously fetch lyrics without blocking the UI thread.
///
/// - Instant cache hits post immediately with zero thread spawn and zero network.
/// - `gen` acts as a monotonic generation token: starting a newer request cancels older in-flight
///   callbacks so rapid track skipping never delivers stale lyrics.
pub fn fetch_async(gen: u64, title: String, artist: String, duration: f64, post: Post<LyricsResult>) {
    LATEST_GEN.store(gen, Ordering::SeqCst);
    let key = cache_key(&title, &artist);
    if let Some(hit) = cache_get(&key) {
        post(LyricsResult { gen, key, lyrics: hit });
        return;
    }
    crate::util::thread("lyrics", move || {
        if LATEST_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let lyrics = fetch_sync(&title, &artist, duration);
        if LATEST_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        post(LyricsResult { gen, key, lyrics });
    });
}

// --- Zero-dependency UTF-8-safe JSON parser for lrclib.net responses ---

struct Json<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Json<'a> {
    fn new(s: &'a str) -> Self {
        Self { b: s.as_bytes(), i: 0 }
    }

    fn ws(&mut self) {
        while let Some(&c) = self.b.get(self.i) {
            if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, ch: u8) -> bool {
        self.ws();
        if self.b.get(self.i) == Some(&ch) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        while let Some(&c) = self.b.get(self.i) {
            self.i += 1;
            match c {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.b.get(self.i)?;
                    self.i += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let u1 = self.hex4()?;
                            if (0xD800..=0xDBFF).contains(&u1)
                                && self.b.get(self.i..self.i + 2) == Some(b"\\u")
                            {
                                self.i += 2;
                                let u2 = self.hex4()?;
                                if (0xDC00..=0xDFFF).contains(&u2) {
                                    let cp = 0x10000 + (((u1 as u32 - 0xD800) << 10) | (u2 as u32 - 0xDC00));
                                    if let Some(ch) = char::from_u32(cp) {
                                        out.push(ch);
                                    }
                                }
                            } else if let Some(ch) = char::from_u32(u1 as u32) {
                                out.push(ch);
                            }
                        }
                        _ => out.push(esc as char),
                    }
                }
                _ => {
                    // Advance through multi-byte UTF-8 safely without ever slicing mid-character.
                    let start = self.i - 1;
                    while let Some(&nb) = self.b.get(self.i) {
                        if nb == b'"' || nb == b'\\' {
                            break;
                        }
                        self.i += 1;
                    }
                    if let Ok(chunk) = std::str::from_utf8(&self.b[start..self.i]) {
                        out.push_str(chunk);
                    }
                }
            }
        }
        None
    }

    fn hex4(&mut self) -> Option<u16> {
        let slice = self.b.get(self.i..self.i + 4)?;
        let s = std::str::from_utf8(slice).ok()?;
        let val = u16::from_str_radix(s, 16).ok()?;
        self.i += 4;
        Some(val)
    }

    fn number(&mut self) -> Option<f64> {
        self.ws();
        let start = self.i;
        while let Some(&c) = self.b.get(self.i) {
            if matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                self.i += 1;
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }

    fn bool_val(&mut self) -> Option<bool> {
        self.ws();
        if self.b.get(self.i..self.i + 4) == Some(b"true") {
            self.i += 4;
            Some(true)
        } else if self.b.get(self.i..self.i + 5) == Some(b"false") {
            self.i += 5;
            Some(false)
        } else {
            None
        }
    }

    fn null(&mut self) -> bool {
        self.ws();
        if self.b.get(self.i..self.i + 4) == Some(b"null") {
            self.i += 4;
            true
        } else {
            false
        }
    }

    fn skip_value(&mut self) -> bool {
        match self.peek() {
            Some(b'"') => self.string().is_some(),
            Some(b'{') => {
                self.i += 1;
                if self.eat(b'}') {
                    return true;
                }
                loop {
                    if self.string().is_none() || !self.eat(b':') || !self.skip_value() {
                        return false;
                    }
                    if self.eat(b'}') {
                        return true;
                    }
                    if !self.eat(b',') {
                        return false;
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                if self.eat(b']') {
                    return true;
                }
                loop {
                    if !self.skip_value() {
                        return false;
                    }
                    if self.eat(b']') {
                        return true;
                    }
                    if !self.eat(b',') {
                        return false;
                    }
                }
            }
            Some(b't') | Some(b'f') => self.bool_val().is_some(),
            Some(b'n') => self.null(),
            Some(_) => self.number().is_some(),
            None => false,
        }
    }

    fn item(&mut self) -> Option<LrclibItem> {
        if !self.eat(b'{') {
            return None;
        }
        let mut out = LrclibItem::default();
        if self.eat(b'}') {
            return Some(out);
        }
        loop {
            let key = self.string()?;
            if !self.eat(b':') {
                return None;
            }
            match key.as_str() {
                "trackName" => {
                    if !self.null() {
                        out.track_name = self.string().unwrap_or_default();
                    }
                }
                "artistName" => {
                    if !self.null() {
                        out.artist_name = self.string().unwrap_or_default();
                    }
                }
                "duration" => {
                    if !self.null() {
                        out.duration = self.number().unwrap_or(0.0);
                    }
                }
                "instrumental" => {
                    if !self.null() {
                        out.instrumental = self.bool_val().unwrap_or(false);
                    }
                }
                "syncedLyrics" => {
                    if !self.null() {
                        out.synced_lyrics = self.string().unwrap_or_default();
                    }
                }
                "plainLyrics" => {
                    if !self.null() {
                        out.plain_lyrics = self.string().unwrap_or_default();
                    }
                }
                _ => {
                    if !self.skip_value() {
                        return None;
                    }
                }
            }
            if self.eat(b'}') {
                return Some(out);
            }
            if !self.eat(b',') {
                return None;
            }
        }
    }
}

fn parse_item_json(s: &str) -> Option<LrclibItem> {
    Json::new(s).item()
}

fn parse_items_json(s: &str) -> Vec<LrclibItem> {
    let mut j = Json::new(s);
    if !j.eat(b'[') {
        return Vec::new();
    }
    let mut out = Vec::new();
    if j.eat(b']') {
        return out;
    }
    while let Some(it) = j.item() {
        out.push(it);
        if j.eat(b']') || !j.eat(b',') {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_query_strips_youtube_noise_and_splits_artist_title() {
        assert_eq!(
            clean_query("Daft Punk - Get Lucky (Official Audio) [HD] ft. Pharrell Williams", ""),
            ("Get Lucky".to_string(), "Daft Punk".to_string()),
        );
        assert_eq!(
            clean_query("Rick Astley - Never Gonna Give You Up (Official Music Video) [4K Remastered]", "RickAstleyVEVO"),
            ("Never Gonna Give You Up".to_string(), "Rick Astley".to_string()),
        );
        assert_eq!(
            clean_query("Blinding Lights (Official Visualizer)", "The Weeknd - Topic"),
            ("Blinding Lights".to_string(), "The Weeknd".to_string()),
        );
        // Preserves meaningful non-noise parentheses inside song titles!
        assert_eq!(
            clean_query("Don't You (Forget About Me) (Remastered 2001)", "Simple Minds"),
            ("Don't You (Forget About Me)".to_string(), "Simple Minds".to_string()),
        );
    }

    #[test]
    fn parse_lrc_handles_centiseconds_millis_multi_timestamps_and_offset() {
        let lrc = "\
[ar:Daft Punk]
[ti:Get Lucky]
[offset:500]
[00:31.50][01:45.250] Like the legend of the phoenix
[00:35.40] <00:35.40>All <00:35.80>ends with beginnings
[00:39.00]
[00:40] What keeps the planet spinning
";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 4);
        // +500ms offset shifts timestamps 0.5s earlier.
        assert!((lines[0].time - 31.0).abs() < 1e-4);
        assert_eq!(lines[0].text, "Like the legend of the phoenix");
        assert!((lines[1].time - 34.9).abs() < 1e-4);
        assert_eq!(lines[1].text, "All ends with beginnings");
        assert!((lines[2].time - 39.5).abs() < 1e-4);
        assert_eq!(lines[2].text, "What keeps the planet spinning");
        assert!((lines[3].time - 104.75).abs() < 1e-4);
        assert_eq!(lines[3].text, "Like the legend of the phoenix");
    }

    #[test]
    fn active_line_binary_search_tracks_timestamps_accurately() {
        let lyrics = Lyrics {
            synced: vec![
                LyricLine { time: 10.0, text: "Line 0".into() },
                LyricLine { time: 20.5, text: "Line 1".into() },
                LyricLine { time: 30.0, text: "Line 2".into() },
            ],
            plain: vec![],
            instrumental: false,
        };
        assert_eq!(lyrics.active_line(0.0), None);
        assert_eq!(lyrics.active_line(9.99), None);
        assert_eq!(lyrics.active_line(10.0), Some(0));
        assert_eq!(lyrics.active_line(20.49), Some(0));
        assert_eq!(lyrics.active_line(20.5), Some(1));
        assert_eq!(lyrics.active_line(99.0), Some(2));
        assert_eq!(Lyrics::default().active_line(15.0), None);
    }

    #[test]
    fn json_parser_handles_unicode_surrogates_and_nulls() {
        let raw = r#"[{"id":1,"trackName":"Canción \uD83C\uDFB5","artistName":"Niño","duration":214.5,"instrumental":false,"syncedLyrics":"[00:05.00] Hola niño\n[00:10.00] Otra línea","plainLyrics":null}]"#;
        let items = parse_items_json(raw);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].track_name, "Canción 🎵");
        assert_eq!(items[0].artist_name, "Niño");
        assert!((items[0].duration - 214.5).abs() < 1e-4);
        let lyr = items[0].clone().into_lyrics().unwrap();
        assert_eq!(lyr.synced.len(), 2);
        assert_eq!(lyr.synced[0].text, "Hola niño");
        assert!(lyr.plain.is_empty());
    }

    #[test]
    fn candidate_scoring_prefers_synced_and_close_duration() {
        let plain_close = LrclibItem {
            track_name: "Get Lucky".into(),
            artist_name: "Daft Punk".into(),
            duration: 369.0,
            instrumental: false,
            synced_lyrics: String::new(),
            plain_lyrics: "Like the legend".into(),
        };
        let synced_close = LrclibItem {
            track_name: "Get Lucky".into(),
            artist_name: "Daft Punk".into(),
            duration: 367.0,
            instrumental: false,
            synced_lyrics: "[00:31.48] Like the legend".into(),
            plain_lyrics: "Like the legend".into(),
        };
        let synced_wrong_song = LrclibItem {
            track_name: "Completely Unrelated".into(),
            artist_name: "Other Band".into(),
            duration: 369.0,
            instrumental: false,
            synced_lyrics: "[00:01.00] Nope".into(),
            plain_lyrics: String::new(),
        };
        let best = pick_best(vec![plain_close, synced_wrong_song, synced_close], "Get Lucky", "Daft Punk", 369.0).unwrap();
        assert!(best.is_synced());
        assert_eq!(best.synced[0].text, "Like the legend");
    }

    #[test]
    fn lru_cache_evicts_past_capacity_and_normalizes_keys() {
        clear_cache();
        for i in 0..20 {
            let k = cache_key(&format!("Song {i}"), "Artist");
            cache_put(k, Some(Lyrics { synced: vec![LyricLine { time: 1.0, text: format!("Line {i}") }], plain: vec![], instrumental: false }));
        }
        // Oldest entries (0..4) were evicted; newest survive.
        assert!(cached("Song 0", "Artist").is_none());
        assert!(cached("Song 19 (Official Video)", "Artist - Topic").is_some());
        clear_cache();
    }

    #[test]
    #[ignore = "hits live lrclib.net"]
    fn live_lrclib_fetch_returns_synced_lyrics_for_youtube_noisy_title() {
        clear_cache();
        let lyr = fetch_sync("Daft Punk - Get Lucky (Official Audio) ft. Pharrell Williams", "DaftPunkVEVO", 369.0)
            .expect("should fetch live synced lyrics");
        assert!(lyr.is_synced(), "expected synced lyrics, got plain={}", lyr.plain.len());
        assert!(lyr.synced.len() >= 10);
        assert!(lyr.active_line(35.0).is_some());
        // Second call must hit LRU cache instantly.
        assert!(cached("Get Lucky", "Daft Punk").is_some());
        clear_cache();
    }
}
