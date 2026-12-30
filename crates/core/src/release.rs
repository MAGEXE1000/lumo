//! New versions: what GitHub says about the newest one, and what is remembered from one run to the next.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// Where releases come from.
pub const REPO: &str = "MAGEXE1000/lumo";
/// The file of a release that is the program.
pub const FILE: &str = "lumo.exe";
/// Optional checksum manifest sibling asset when GitHub omits `asset.digest`.
pub const SUMS_FILE: &str = "SHA256SUMS.txt";
/// Nothing this program has a reason to be bigger than.
pub const LARGEST: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);
impl Version {
    /// `0.2.0`, also with a `v` in front. A beta has more after that and is not for everybody, so it is none.
    pub fn parse(s: &str) -> Option<Version> {
        let mut n = s.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit())));
        let v = Version(n.next()??, n.next()??, n.next()??);
        n.next().is_none().then_some(v)
    }
    /// The one that is running.
    pub fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default()
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Note {
    Head(String),
    Item(String),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub notes: Vec<Note>,
    /// Where the program can be fetched, and the same for somebody who has signed in.
    pub url: String,
    pub api: String,
    pub size: u64,
    /// SHA-256 in small hexadecimal letters.
    pub sum: String,
    pub page: String,
}

/// Parse a `SHA256SUMS.txt` file (standard `<64-hex>  <filename>` or PowerShell `Hash  Name` lines)
/// and return the lowercase 64-char SHA-256 hex digest for `filename`.
pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    let want = filename.to_ascii_lowercase();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?.to_ascii_lowercase();
        let rest = parts.next()?.trim_start_matches('*');
        let base = rest.rsplit(['/', '\\']).next().unwrap_or(rest).to_ascii_lowercase();
        if base == want && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash);
        }
    }
    None
}

/// Locate the sibling `SHA256SUMS.txt` release asset `(browser_download_url, api_url)` when present.
pub fn sum_asset(json: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let asset = v
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| text(a, "name").eq_ignore_ascii_case(SUMS_FILE))?;
    let url = text(asset, "browser_download_url");
    let api = text(asset, "url");
    let ours = url.starts_with(&format!("https://github.com/{REPO}/releases/download/"))
        && api.starts_with(&format!("https://api.github.com/repos/{REPO}/releases/assets/"));
    ours.then_some((url, api))
}

/// The answer of `/repos/…/releases/latest`. A release that lacks anything needed to check the file is none.
pub fn read(json: &str) -> Option<Release> {
    read_with_sum(json, None)
}

/// Parse `/repos/…/releases/latest`, accepting either GitHub's native `asset.digest` (`"sha256:..."`)
/// or an optional verified fallback SHA-256 digest parsed from the sibling `SHA256SUMS.txt` asset.
pub fn read_with_sum(json: &str, fallback_sum: Option<&str>) -> Option<Release> {
    let v: Value = serde_json::from_str(json).ok()?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if ["draft", "prerelease"].iter().any(|k| v.get(k).and_then(Value::as_bool).unwrap_or(false)) {
        return None;
    }
    let file = v.get("assets")?.as_array()?.iter().find(|a| text(a, "name").eq_ignore_ascii_case(FILE))?;
    let digest = text(file, "digest").to_ascii_lowercase();
    let sum: String = digest
        .strip_prefix("sha256:")
        .map(str::to_string)
        .or_else(|| fallback_sum.map(|s| s.trim().to_ascii_lowercase()))?;
    let r = Release {
        version: Version::parse(&text(&v, "tag_name"))?,
        notes: notes(&text(&v, "body")),
        url: text(file, "browser_download_url"),
        api: text(file, "url"),
        size: file.get("size")?.as_u64()?,
        sum,
        page: text(&v, "html_url"),
    };
    let ours = r.url.starts_with(&format!("https://github.com/{REPO}/releases/download/"))
        && r.api.starts_with(&format!("https://api.github.com/repos/{REPO}/releases/assets/"))
        && r.page.starts_with(&format!("https://github.com/{REPO}/releases/"));
    let whole = r.sum.len() == 64 && r.sum.bytes().all(|b| b.is_ascii_hexdigit()) && (1..=LARGEST).contains(&r.size);
    (ours && whole).then_some(r)
}

/// The Markdown of a release as plain lines.
fn notes(md: &str) -> Vec<Note> {
    let mut v: Vec<Note> = vec![];
    // Whether the next line still belongs to the last one.
    let mut on = false;
    for l in md.lines().map(str::trim) {
        if l.is_empty() || l.starts_with("<!--") {
            on = false;
        } else if l.starts_with('#') {
            v.push(Note::Head(plain(l.trim_start_matches('#'))));
            on = false;
        } else if let Some(t) = l.strip_prefix("- ").or(l.strip_prefix("* ")) {
            v.push(Note::Item(plain(t)));
            on = true;
        } else if let (true, Some(Note::Item(t) | Note::Text(t))) = (on, v.last_mut()) {
            *t = format!("{t} {}", plain(l));
        } else {
            v.push(Note::Text(plain(l)));
            on = true;
        }
    }
    v.retain(|n| !matches!(n, Note::Head(t) | Note::Item(t) | Note::Text(t) if t.is_empty()));
    v.truncate(60);
    v
}
/// Without the signs that make words bold, and with links reduced to their words.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('[') {
        let Some((b, c)) = rest[a..].find("](").and_then(|b| Some((a + b, a + b + rest[a + b..].find(')')?))) else { break };
        out += &rest[..a];
        out += &rest[a + 1..b];
        rest = &rest[c + 1..];
    }
    out += rest;
    out.replace("**", "").replace('`', "").trim().chars().take(400).collect()
}

/// Kept in `update.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// The version that ran last.
    pub ran: String,
    /// The newest one the user was told about.
    pub told: String,
    /// One that did not start and was taken back.
    pub failed: String,
    /// Version whose post-update "What's New" changelog the user has already dismissed.
    pub seen_changelog: String,
    /// Newer version whose center-bar update prompt the user explicitly dismissed.
    pub dismissed_update: String,
    /// Cached release notes saved right before `--handover` so the post-update changelog shows instantly.
    pub pending_notes: Vec<Note>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Updated,
    Failed(String),
}
impl Memory {
    /// Called once at every start: is there something to say about the version now running?
    pub fn begin(&mut self, own: Version) -> Option<News> {
        let was = Version::parse(&std::mem::replace(&mut self.ran, own.to_string()));
        match std::mem::take(&mut self.failed) {
            f if !f.is_empty() => Some(News::Failed(f)),
            _ => was.filter(|w| *w < own).map(|_| News::Updated),
        }
    }
    /// Whether this version is still news. It is only once.
    pub fn tell(&mut self, v: Version) -> bool {
        let new = Version::parse(&self.told).is_none_or(|t| t < v);
        if new {
            self.told = v.to_string();
        }
        new
    }
    /// Whether the user already dismissed the center-bar update prompt for version `v`.
    pub fn is_update_dismissed(&self, v: Version) -> bool {
        Version::parse(&self.dismissed_update).is_some_and(|d| d >= v)
    }
    /// Permanently dismiss the center-bar update prompt for `v` until a newer version arrives.
    pub fn dismiss_update(&mut self, v: Version) {
        self.dismissed_update = v.to_string();
    }
    /// Whether the post-update "What's New" changelog should open once for `own`.
    pub fn should_show_changelog(&self, own: Version) -> bool {
        Version::parse(&self.seen_changelog).is_none_or(|s| s < own)
    }
    /// Mark `own`'s changelog as seen so closing it NEVER opens it again for this version.
    pub fn mark_changelog_seen(&mut self, own: Version) {
        self.seen_changelog = own.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(change: impl Fn(&mut Value)) -> Option<Release> {
        let mut v = serde_json::json!({
            "tag_name": "v0.3.0", "draft": false, "prerelease": false, "html_url": "https://github.com/MAGEXE1000/lumo/releases/tag/v0.3.0",
            "body": "## New\r\n\r\n- **Updates** from the [program](https://x.y/z) itself,\r\n  with `notes`\r\n* Second\r\n\r\nThanks!\r\n",
            "assets": [{
                "name": "lumo.exe", "size": 3000000, "digest": "sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
                "url": "https://api.github.com/repos/MAGEXE1000/lumo/releases/assets/1",
                "browser_download_url": "https://github.com/MAGEXE1000/lumo/releases/download/v0.3.0/lumo.exe",
            }],
        });
        change(&mut v);
        read(&v.to_string())
    }

    #[test]
    fn versions() {
        let v = |s| Version::parse(s);
        assert_eq!(v("v0.2.10"), Some(Version(0, 2, 10)));
        assert!(v("0.2.10") > v("0.2.9") && v("1.0.0") > v("0.99.99"));
        for bad in ["", "v", "1.2", "1.2.3.4", "0.3.0-beta", "1.+2.3", "1.2.99999999999"] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert_eq!(Version::own().to_string(), env!("CARGO_PKG_VERSION"));
    }
    #[test]
    fn a_release() {
        let r = answer(|_| {}).unwrap();
        assert_eq!((r.version, r.size), (Version(0, 3, 0), 3_000_000));
        assert!(r.sum.starts_with("ba7816bf"));
        assert_eq!(r.notes, [Note::Head("New".into()), Note::Item("Updates from the program itself, with notes".into()), Note::Item("Second".into()), Note::Text("Thanks!".into())]);
    }
    #[test]
    fn sha256sums_fallback_parses_and_validates() {
        let txt = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  lumo.exe\n0000000000000000000000000000000000000000000000000000000000000000  Lumo-Setup.exe\n";
        let sum = parse_sha256sums(txt, FILE).unwrap();
        assert!(sum.starts_with("ba7816bf"));
        let v = serde_json::json!({
            "tag_name": "v0.3.0", "draft": false, "prerelease": false, "html_url": "https://github.com/MAGEXE1000/lumo/releases/tag/v0.3.0",
            "body": "## What's New\n- Fast updates",
            "assets": [
                {
                    "name": "lumo.exe", "size": 3000000,
                    "url": "https://api.github.com/repos/MAGEXE1000/lumo/releases/assets/1",
                    "browser_download_url": "https://github.com/MAGEXE1000/lumo/releases/download/v0.3.0/lumo.exe",
                },
                {
                    "name": "SHA256SUMS.txt", "size": 256,
                    "url": "https://api.github.com/repos/MAGEXE1000/lumo/releases/assets/2",
                    "browser_download_url": "https://github.com/MAGEXE1000/lumo/releases/download/v0.3.0/SHA256SUMS.txt",
                }
            ],
        });
        let raw = v.to_string();
        assert!(read(&raw).is_none());
        assert!(sum_asset(&raw).is_some());
        let r = read_with_sum(&raw, Some(&sum)).unwrap();
        assert_eq!(r.sum, sum);
    }
    /// Whatever cannot be checked, or comes from somewhere else, is not offered.
    #[test]
    fn not_a_release() {
        assert_eq!(answer(|v| v["prerelease"] = true.into()), None);
        assert_eq!(answer(|v| v["assets"][0]["name"] = "lumo-arm64.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["digest"] = Value::Null), None);
        assert_eq!(answer(|v| v["assets"][0]["digest"] = "sha256:12".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["size"] = (1u64 << 40).into()), None);
        assert_eq!(answer(|v| v["assets"][0]["browser_download_url"] = "https://github.com/other/lumo/releases/download/v0.3.0/lumo.exe".into()), None);
        assert_eq!(answer(|v| v["assets"][0]["browser_download_url"] = "http://github.com/MAGEXE1000/lumo/releases/download/v0.3.0/lumo.exe".into()), None);
        assert_eq!(read(r#"{"message": "Not Found"}"#), None);
    }
    #[test]
    fn told_once() {
        let mut m = Memory::default();
        assert!(m.tell(Version(0, 3, 0)) && !m.tell(Version(0, 3, 0)) && !m.tell(Version(0, 2, 9)) && m.tell(Version(0, 3, 1)));
    }
    #[test]
    fn dismiss_update_and_changelog_once() {
        let mut m = Memory::default();
        assert!(!m.is_update_dismissed(Version(0, 7, 0)));
        m.dismiss_update(Version(0, 7, 0));
        assert!(m.is_update_dismissed(Version(0, 7, 0)));
        assert!(!m.is_update_dismissed(Version(0, 7, 1)));
        assert!(m.should_show_changelog(Version(0, 7, 0)));
        m.mark_changelog_seen(Version(0, 7, 0));
        assert!(!m.should_show_changelog(Version(0, 7, 0)));
        assert!(m.should_show_changelog(Version(0, 7, 1)));
    }
    #[test]
    fn after_an_update() {
        let mut m = Memory::default();
        // The very first start is no update.
        assert_eq!(m.begin(Version(0, 2, 0)), None);
        assert_eq!(m.begin(Version(0, 3, 0)), Some(News::Updated));
        assert_eq!(m.begin(Version(0, 3, 0)), None);
        // Back to an old one by hand.
        assert_eq!(m.begin(Version(0, 2, 0)), None);
        m.failed = "0.3.1".into();
        assert_eq!(m.begin(Version(0, 2, 0)), Some(News::Failed("0.3.1".into())));
        assert_eq!(m.begin(Version(0, 2, 0)), None);
    }
}
