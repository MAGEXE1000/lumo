//! Installed apps, their icons, and what is pinned to the Windows taskbar.
use crate::image::{self, Pixels};
use crate::util::{reg_bytes, reg_keys, reg_text, reg_u32, take};
use crate::Post;
use lumo_core::removal::{self, Entries, Entry, Remove};
use lumo_core::tasks::Shortcut;
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME};
use windows::Win32::System::Com::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_NAME};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, INFINITE};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, PrivateExtractIconsW, HICON, LR_DEFAULTCOLOR};

/// Ensure COM is initialized on the calling thread before invoking Shell / WIC APIs.
fn ensure_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn non_empty_pixels(p: Pixels) -> Option<Pixels> {
    (p.w > 0 && p.h > 0 && p.bgra.as_chunks::<4>().0.iter().any(|px| px[3] > 8)).then_some(p)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// The name Windows knows it by, valid under `shell:AppsFolder`; a `steam:` link for games.
    pub id: String,
    pub name: String,
    /// The program behind the shortcut, if there is one.
    pub target: String,
    /// The folder of a package or a game.
    pub place: String,
    pub remove: Remove,
    /// True for driver/virtual-adapter helpers, uninstallers, docs/readmes, directory links,
    /// and CLI helper scripts that stay hidden from Start browsing & casual search unless
    /// the user explicitly searches for them.
    pub hidden_by_default: bool,
}

fn prop(i: &IShellItem2, k: &PROPERTYKEY) -> String {
    unsafe { i.GetString(k).map(take).unwrap_or_default() }
}

/// Known to Windows by these names, but not to the bindings.
const fn package(pid: u32) -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid }
}
const PACKAGE_PLACE: PROPERTYKEY = package(15);
const PACKAGE_NAME: PROPERTYKEY = package(21);

/// Normalize a Windows filesystem path for reliable case-insensitive identity matching.
pub fn normalize_path(path: &str) -> String {
    let mut s = path.trim().trim_matches('"').trim().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

/// Lowercase executable filename stem (without `.exe` / extension).
pub fn exe_stem(path: &str) -> String {
    let norm = normalize_path(path);
    let file = norm.rsplit('\\').next().unwrap_or(&norm);
    file.strip_suffix(".exe")
        .or_else(|| file.rsplit_once('.').map(|(stem, _)| stem))
        .unwrap_or(file)
        .to_string()
}

/// Whether shortcut arguments select a distinct identity (browser profile, web app, or custom
/// shell/script prompt) rather than harmless launcher telemetry such as Brave's
/// `--source-shortcut-location=taskbar`.
fn is_distinguishing_args(target: &str, args: &str) -> bool {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return false;
    }
    let stem = exe_stem(target);
    // System shells and generic script/runtime hosts with arguments are distinct specialized shortcuts.
    if matches!(
        stem.as_str(),
        "cmd" | "powershell" | "pwsh" | "wscript" | "cscript" | "mshta" | "rundll32" | "mmc" | "javaw" | "java" | "python" | "pythonw" | "node" | "chrome_proxy"
    ) {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    // Explicit profile / web-app / isolated-instance switches always stay distinct.
    if [
        "--profile-directory",
        "--user-data-dir",
        "--app=",
        "--app-id=",
        "-profile",
        "--new-instance",
        "--webapp",
    ]
    .iter()
    .any(|flag| low.contains(flag))
    {
        return true;
    }
    // Check if every whitespace-separated token is a harmless source/telemetry flag.
    let mut meaningful = false;
    for tok in low.split_whitespace() {
        let harmless = tok.starts_with("--source-shortcut-location=")
            || tok.starts_with("--launch-source=")
            || tok.starts_with("/source=")
            || matches!(tok, "--from-taskbar" | "--from-start-menu" | "--start-maximized");
        if !harmless {
            meaningful = true;
            break;
        }
    }
    meaningful
}

/// Shortcuts that hand something to a common program, such as a prepared command prompt, must
/// not claim every window of that program. The string holds the shortcut's arguments.
fn own_targets(v: Vec<(App, String)>) -> Vec<App> {
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let plain: std::collections::HashSet<String> = v
        .iter()
        .filter(|(a, args)| !is_distinguishing_args(&a.target, args))
        .map(|(a, _)| normalize_path(&a.target))
        .collect();
    v.into_iter()
        .map(|(mut a, args)| {
            let t = normalize_path(&a.target);
            if is_distinguishing_args(&a.target, &args) && (t.starts_with(&windows) || plain.contains(&t)) {
                a.target.clear();
            }
            a
        })
        .collect()
}

/// Pure classifier identifying Start Menu utility/driver clutter that should not appear in
/// Start browsing or casual search unless the user explicitly searches for it.
pub fn is_hidden_utility(name: &str, id: &str, target: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let i = id.trim().to_ascii_lowercase();
    let t = normalize_path(target);
    let stem = exe_stem(&t);

    if n.is_empty() {
        return true;
    }
    // Virtual network adapter / TAP / DCO driver installers (e.g. OpenVPN `Add a new dco-win...`, `Add a new TAP...`).
    if n.contains("dco-win")
        || n.contains("tap-windows")
        || (n.starts_with("add a new ") && (n.contains("adapter") || n.contains("tap") || n.contains("dco") || n.contains("driver")))
        || ((n.starts_with("delete all ") || n.starts_with("remove ") || n.starts_with("install ")) && (n.contains("tap") || n.contains("dco-win") || n.contains("virtual network adapter")))
        || matches!(stem.as_str(), "tapctl" | "tapinstall" | "devcon" | "pnputil")
    {
        return true;
    }
    // Uninstall / Repair / Modify / Reset maintenance shortcuts.
    if n == "uninstall"
        || n == "uninstaller"
        || n.starts_with("uninstall ")
        || n.starts_with("desinstalar ")
        || n.starts_with("repair ")
        || n.starts_with("modify ")
        || n.contains(" - uninstall")
        || n.contains("uninstaller")
        || n.contains("reset preferences")
        || n.contains("reset settings")
        || n.contains("clear cache")
        || stem.starts_with("unins")
        || matches!(stem.as_str(), "uninstall" | "uninst" | "msiexec")
    {
        return true;
    }
    // Documentation / Readme / Manual / Help / License / Website links.
    if [
        ".url", ".chm", ".hlp", ".txt", ".md", ".pdf", ".html", ".htm", ".rtf", ".bat", ".cmd", ".vbs", ".wsf", ".inf", ".reg",
    ]
    .iter()
    .any(|ext| t.ends_with(ext) || i.ends_with(ext))
        || t.starts_with("http://")
        || t.starts_with("https://")
        || i.starts_with("http://")
        || i.starts_with("https://")
    {
        return true;
    }
    if matches!(
        n.as_str(),
        "readme" | "read me" | "manual" | "documentation" | "release notes" | "changelog" | "license" | "licence" | "eula" | "website" | "web site" | "what's included" | "help"
    ) || [
        " readme",
        " manual",
        " manual page",
        " documentation",
        " release notes",
        " changelog",
        " license",
        " licence",
        " website",
        " web site",
        " howto",
        " wiki",
        " windows notes",
        " support center",
        " classic help",
        " file directory",
        " log directory",
        " sample configuration",
        " configuration files",
    ]
    .iter()
    .any(|suf| n.ends_with(suf) || n.contains(suf))
        || n.ends_with(" help")
        || n.ends_with(" support")
    {
        return true;
    }
    false
}

/// Whether an explicit user search query specifically asks for a hidden utility app
/// (keeps clutter out of Start browse and 1-2 char casual queries, while remaining findable
/// when the user types its specific name such as `"tap"`, `"dco"`, or `"uninstall"`).
pub fn matches_explicit_hidden_query(app: &App, query: &str) -> bool {
    if !app.hidden_by_default {
        return true;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.chars().count() < 3 {
        return false;
    }
    let name_low = app.name.to_ascii_lowercase();
    let stem = exe_stem(&app.target);
    if !stem.is_empty() && stem.contains(&q) {
        return true;
    }
    if q.chars().count() >= 4 && name_low.contains(&q) {
        return true;
    }
    // 3+ char token match against distinctive words in the app's name (ignoring generic words).
    const GENERIC: &[&str] = &["add", "new", "the", "for", "and", "app", "win", "all"];
    if GENERIC.contains(&q.as_str()) {
        return false;
    }
    name_low
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok.len() >= 3 && (tok == q || (q.len() >= 3 && tok.starts_with(&q))))
}

/// Everything in the Start menu's app list.
pub fn installed() -> Vec<App> {
    let inbox: std::collections::HashSet<String> = reg_keys(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\InboxApplications")
        .into_iter()
        .map(|k| k.to_ascii_lowercase())
        .collect();
    let read = || -> Result<Vec<(App, String)>> {
        unsafe {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let list: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            let mut out = vec![];
            loop {
                let mut one = [None];
                let mut n = 0;
                if list.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                let Some(i) = one[0].take() else { break };
                let Ok(id) = i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) else { continue };
                let Ok(name) = i.GetDisplayName(SIGDN_NORMALDISPLAY) else { continue };
                let i = i.cast::<IShellItem2>().ok();
                let get = |k| i.as_ref().map(|i| prop(i, k)).unwrap_or_default();
                let mut a = App { id: take(id), name: take(name), target: get(&PKEY_Link_TargetParsingPath), ..Default::default() };
                if a.id.contains('!') {
                    a.place = get(&PACKAGE_PLACE);
                    a.remove = removable(get(&PACKAGE_NAME), &a.place, &inbox);
                }
                out.push((a, get(&PKEY_Link_Arguments)));
            }
            Ok(out)
        }
    };
    let mut v = own_targets(read().unwrap_or_default());
    // Manuals and web links next to programs only get in the way.
    v.retain(|a| {
        let t = normalize_path(&a.target);
        let id_low = a.id.to_ascii_lowercase();
        !(t.starts_with("http")
            || id_low.starts_with("http")
            || [".url", ".chm", ".txt", ".pdf", ".html", ".htm", ".rtf"].iter().any(|e| t.ends_with(e) || id_low.ends_with(e)))
    });
    for a in &mut v {
        a.hidden_by_default = is_hidden_utility(&a.name, &a.id, &a.target)
            || (!a.target.is_empty() && Path::new(&a.target).is_dir());
    }
    let entries = Entries::new(entries());
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase() + "\\";
    for a in v.iter_mut().filter(|a| !a.id.contains('!')) {
        // What only starts a part of Windows can still have been installed.
        let own = a.target.get(1..3) == Some(":\\") && !a.target.to_lowercase().starts_with(&windows);
        a.remove = match (a.id.strip_prefix(STEAM), entries.find(&a.name, if own { &a.target } else { "" })) {
            (Some(n), _) => Remove::Steam(n.into()),
            (_, Some(e)) => Remove::Entry(e.clone()),
            _ if own => Remove::List,
            _ => Remove::No,
        };
    }
    drop(entries);
    drop(inbox);
    crate::util::give_back();
    v
}
fn removable(full: String, place: &str, inbox: &std::collections::HashSet<String>) -> Remove {
    // Avoid loading Windows.StateRepository.dll (~5.6 MB) just to check inbox package origin:
    // Windows' InboxApplications registry key and SystemApps paths identify inbox apps cleanly.
    let needed = ["Microsoft.SecHealthUI_", "Microsoft.DesktopAppInstaller_"].iter().any(|n| full.starts_with(n));
    let low_place = place.to_ascii_lowercase();
    let is_system = low_place.contains("\\windows\\systemapps\\") || low_place.contains("\\windows\\immersivecontrolpanel\\");
    if !full.is_empty() && !needed && !is_system && !inbox.contains(&full.to_ascii_lowercase()) {
        Remove::Package(full)
    } else {
        Remove::No
    }
}

const LISTS: [(HKEY, &str); 3] = [
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];
/// What "Installed apps" in the settings of Windows lists, except packages.
fn entries() -> Vec<Entry> {
    let mut out = vec![];
    for (n, (root, list)) in LISTS.into_iter().enumerate() {
        for k in reg_keys(root, list) {
            let at = format!("{list}\\{k}");
            let text = |v| reg_text(root, &at, v).unwrap_or_default();
            let on = |v| reg_u32(root, &at, v) == Some(1);
            let name = text("DisplayName");
            if name.is_empty() || on("SystemComponent") || on("NoRemove") || !text("ParentKeyName").is_empty() {
                continue;
            }
            let mut command = removal::msi(&text("UninstallString"));
            if command.is_empty() && on("WindowsInstaller") {
                command = format!("MsiExec.exe /X{k}");
            }
            if !command.is_empty() {
                out.push(Entry { key: format!("{n}{k}"), name, place: text("InstallLocation"), icon: text("DisplayIcon"), command });
            }
        }
    }
    out
}
/// Whether an entry is still in the list.
pub fn listed(e: &Entry) -> bool {
    let list = e.key.get(..1).and_then(|n| LISTS.get(n.parse::<usize>().ok()?));
    list.is_some_and(|(root, list)| reg_text(*root, &format!("{list}\\{}", &e.key[1..]), "DisplayName").is_some())
}

/// Start whatever removes an app. `Ok(false)`: somebody has thought better of it.
/// A package is gone when this returns; everything else asks its own questions and takes its time.
pub fn uninstall(r: &Remove) -> std::result::Result<bool, String> {
    let (program, args) = match r {
        Remove::No | Remove::List => return Ok(false),
        Remove::Package(full) => {
            use windows::Management::Deployment::PackageManager;
            let gone = PackageManager::new().and_then(|m| m.RemovePackageAsync(&HSTRING::from(full))).and_then(|o| o.join());
            let error = gone.and_then(|d| Ok((d.ExtendedErrorCode()?, d.ErrorText()?))).map_err(|e| e.message())?;
            return if error.0.is_ok() { Ok(true) } else { Err(Error::from(error.0).message()) };
        }
        Remove::Steam(n) => (format!("steam://uninstall/{n}"), String::new()),
        Remove::Entry(e) => removal::split(&e.command, |p| Path::new(p).is_file()),
    };
    if crate::util::run(&program, &args, false) {
        return Ok(true);
    }
    let e = Error::from_thread();
    if e.code() == ERROR_CANCELLED.to_hresult() {
        Ok(false)
    } else {
        Err(e.message())
    }
}

const STEAM: &str = "steam://rungameid/";
fn steam_libs() -> Vec<PathBuf> {
    use lumo_core::feeds::vdf;
    let Some(root) = reg_text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") else { return vec![] };
    let mut libs = vec![PathBuf::from(&root)];
    if let Ok(t) = std::fs::read_to_string(PathBuf::from(&root).join("steamapps/libraryfolders.vdf")) {
        libs.extend(vdf(&t, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))));
    }
    let mut seen = std::collections::HashSet::new();
    libs.retain(|p| seen.insert(p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()));
    libs
}
/// Installed Steam games.
pub fn steam() -> Vec<App> {
    use lumo_core::feeds::vdf;
    let mut out: Vec<App> = vec![];
    for l in steam_libs() {
        for f in std::fs::read_dir(l.join("steamapps")).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(f.path()) else { continue };
            if let (Some(id), Some(name)) = (vdf(&t, "appid").first(), vdf(&t, "name").first()) {
                let place = vdf(&t, "installdir").first().map(|d| l.join("steamapps/common").join(d).to_string_lossy().replace('/', "\\")).unwrap_or_default();
                let remove = Remove::Steam(id.to_string());
                let id = format!("{STEAM}{id}");
                if !name.starts_with("Steamworks") && !out.iter().any(|a| a.id == id) {
                    out.push(App { id, name: name.to_string(), place, remove, ..Default::default() });
                }
            }
        }
    }
    out
}

fn item(id: &str) -> Result<IShellItem> {
    unsafe {
        let direct = id.contains(":\\") || id.starts_with("\\\\") || id.starts_with("::");
        let p = if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") };
        SHCreateItemFromParsingName(&HSTRING::from(p), None)
    }
}

/// Resolve a friendly display name for a non-path AUMID (Office, UWP, MSIX, PWA)
/// via `shell:AppsFolder\<id>` (`SIGDN_NORMALDISPLAY`). Returns `None` if empty or raw.
pub fn aumid_display_name(id: &str) -> Option<String> {
    let id = id.trim();
    if id.is_empty() || id.contains(":\\") || id.starts_with("\\\\") || id.starts_with("tray:") {
        return None;
    }
    ensure_com();
    let display = unsafe { item(id).ok()?.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(take)? };
    let clean = display.trim();
    if clean.is_empty()
        || clean.starts_with("ms-resource:")
        || clean.starts_with('@')
        || clean.eq_ignore_ascii_case(id)
    {
        return None;
    }
    Some(clean.to_string())
}

/// The program behind a shortcut, and the arguments it is started with.
fn behind(id: &str) -> (String, String) {
    let Some(i) = item(id).ok().and_then(|i| i.cast::<IShellItem2>().ok()) else { return Default::default() };
    // Windows fills in `%windir%` and the like for a shortcut, but not for a program.
    let mut args = vec![0u16; 32_768];
    unsafe { ExpandEnvironmentStringsW(&HSTRING::from(prop(&i, &PKEY_Link_Arguments)), Some(&mut args)) };
    (prop(&i, &PKEY_Link_TargetParsingPath), crate::util::text(&args))
}

/// Extract a crisp high-DPI icon directly from an executable (preferring UWP unplated PNGs
/// for packaged apps, then `PrivateExtractIconsW`, then `SHDefExtractIconW`) without bloating
/// Shell's persistent 256×256 image list cache.
pub fn exe_icon(exe: &str, px: i32) -> Option<Pixels> {
    let px = px.clamp(16, 128);
    if exe.is_empty() {
        return None;
    }
    if let Some(p) = package_icon(exe, px as u32).and_then(non_empty_pixels) {
        return Some(image::trim(p));
    }
    let wide = HSTRING::from(exe);
    let units: Vec<u16> = exe.encode_utf16().collect();
    if units.len() < 260 {
        let mut path260 = [0u16; 260];
        path260[..units.len()].copy_from_slice(&units);
        let mut icons = [HICON::default()];
        let got = unsafe { PrivateExtractIconsW(&path260, 0, px, px, Some(&mut icons), None, LR_DEFAULTCOLOR.0) };
        if got > 0 && !icons[0].is_invalid() {
            let p = image::from_hicon(icons[0]).and_then(non_empty_pixels);
            unsafe {
                let _ = DestroyIcon(icons[0]);
            }
            if let Some(p) = p {
                return Some(image::trim(p.fit(px as u32)));
            }
        }
    }
    let mut h = HICON::default();
    if unsafe { SHDefExtractIconW(&wide, 0, 0, Some(&mut h), None, px as u32) }.is_ok() && !h.is_invalid() {
        let p = image::from_hicon(h).and_then(non_empty_pixels);
        unsafe {
            let _ = DestroyIcon(h);
        }
        if let Some(p) = p {
            return Some(image::trim(p.fit(px as u32)));
        }
    }
    // ExtractIconExW + SHGetFileInfoW fallback for legacy 32-bit/non-standard PE executables & shortcuts.
    let mut large = HICON::default();
    if unsafe { ExtractIconExW(&wide, 0, Some(&mut large), None, 1) } > 0 && !large.is_invalid() {
        let p = image::from_hicon(large).and_then(non_empty_pixels);
        unsafe {
            let _ = DestroyIcon(large);
        }
        if let Some(p) = p {
            return Some(image::trim(p.fit(px as u32)));
        }
    }
    shell_file_icon(exe, px)
}

/// Extract a file/shortcut/known-extension icon via `SHGetFileInfoW(SHGFI_ICON | SHGFI_LARGEICON)`.
fn shell_file_icon(path: &str, px: i32) -> Option<Pixels> {
    if path.is_empty() {
        return None;
    }
    let mut info = SHFILEINFOW::default();
    let flags = if Path::new(path).exists() {
        SHGFI_ICON | SHGFI_LARGEICON
    } else {
        SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES
    };
    let ok = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(path),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if ok != 0 && !info.hIcon.is_invalid() {
        let p = image::from_hicon(info.hIcon).and_then(non_empty_pixels);
        unsafe {
            let _ = DestroyIcon(info.hIcon);
        }
        if let Some(p) = p {
            return Some(image::trim(p.fit(px as u32)));
        }
    }
    None
}

/// Try `IExtractIconW` + `IShellItemImageFactory` (`ICONONLY` then `RESIZETOFIT`) on a shell item.
unsafe fn item_icon(it: &IShellItem, px: i32) -> Option<Pixels> {
    if let Some(p) = drawn(it, px).and_then(non_empty_pixels) {
        return Some(image::trim(p));
    }
    if let Ok(f) = it.cast::<IShellItemImageFactory>() {
        for flags in [SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT, SIIGBF_BIGGERSIZEOK] {
            if let Ok(b) = f.GetImage(SIZE { cx: px, cy: px }, flags) {
                let p = image::from_hbitmap(b).and_then(non_empty_pixels);
                let _ = DeleteObject(b.into());
                if let Some(p) = p {
                    return Some(image::trim(p.fit(px as u32)));
                }
            }
        }
    }
    None
}

/// The icon of an app id or of any file. `px` is the wanted size in pixels.
pub fn icon(id: &str, px: i32) -> Option<Pixels> {
    if id.trim().is_empty() {
        return None;
    }
    ensure_com();
    let px = px.clamp(16, 128);
    if let Some(app) = id.strip_prefix(STEAM) {
        return steam_icon(app, px);
    }
    // 1. Packaged MSIX/UWP manifest PNG (highest crispness, zero shell image list bloat).
    if let Some(root) = package_root(id) {
        if let Some(p) = package_icon_at(&root, px as u32).and_then(non_empty_pixels) {
            return Some(image::trim(p));
        }
    }
    let low = id.to_ascii_lowercase();
    // 2. Direct `.lnk` shortcut: honor explicit `IconLocation`, then resolved target exe.
    if id.contains(":\\") && low.ends_with(".lnk") {
        if let Some(ico) = shortcut_icon_path(id) {
            let ico_low = ico.to_ascii_lowercase();
            if [".png", ".ico", ".jpg", ".jpeg", ".bmp"].iter().any(|e| ico_low.ends_with(e)) {
                if let Ok(p) = image::load(&ico, px as u32) {
                    if let Some(p) = non_empty_pixels(p) {
                        return Some(image::trim(p));
                    }
                }
            } else if let Some(p) = exe_icon(&ico, px) {
                return Some(p);
            }
        }
        if let Some(s) = resolve_shortcut(id) {
            if !s.program.is_empty() {
                if let Some(p) = exe_icon(&s.program, px) {
                    return Some(p);
                }
            }
        }
    }
    // 3. Direct executable icon extraction avoids instantiating IShellItem / Windows.Storage.
    if id.contains(":\\") && low.ends_with(".exe") && Path::new(id).is_file() {
        if let Some(p) = exe_icon(id, px) {
            return Some(p);
        }
    }
    unsafe {
        // 4. Shell item via `shell:AppsFolder\<id>` (or direct filesystem path) with multi-flag fallback.
        if let Ok(it) = item(id) {
            if let Some(p) = item_icon(&it, px) {
                return Some(p);
            }
            // If `shell:AppsFolder\<id>` resolves to a target executable, extract directly from it.
            if let Ok(it2) = it.cast::<IShellItem2>() {
                let target = prop(&it2, &PKEY_Link_TargetParsingPath);
                if !target.is_empty() && Path::new(&target).is_file() {
                    if let Some(p) = exe_icon(&target, px) {
                        return Some(p);
                    }
                }
            }
        }
        // 5. Fallback for non-`!App` UWP AUMIDs (e.g. `Microsoft.ScreenSketch_8wekyb3d8bbwe!SnippingTool`):
        //    retry `shell:AppsFolder\<Family>!App` so Snipping Tool and Store apps never drop to a letter tile!
        if let Some((family, app_part)) = id.split_once('!') {
            if !app_part.eq_ignore_ascii_case("App") {
                if let Ok(it) = item(&format!("{family}!App")) {
                    if let Some(p) = item_icon(&it, px) {
                        return Some(p);
                    }
                }
            }
        }
    }
    // 6. `SHGetFileInfoW` fallback (handles `.msc`, `.url`, broken legacy shortcuts, or custom extensions).
    if id.contains(":\\") {
        if let Some(p) = shell_file_icon(id, px) {
            return Some(p);
        }
    }
    // 7. Registered `AppUserModelId\...\IconUri` fallback.
    sender_icon(id)
}

/// Resolve a packaged app's install folder from an AUMID (`Family!App`), package family name, or
/// an executable path inside `WindowsApps\<PackageFullName>\...`.
pub fn package_root(id: &str) -> Option<PathBuf> {
    if id.contains(":\\") {
        let mut cur = Path::new(id);
        for _ in 0..5 {
            cur = cur.parent()?;
            if cur.join("AppxManifest.xml").is_file() {
                return Some(cur.to_path_buf());
            }
        }
        return None;
    }
    let family = id.split('!').next()?.trim();
    if family.is_empty() || !family.contains('_') {
        return None;
    }
    let (pkg_name, pub_id) = family.rsplit_once('_')?;
    if pkg_name.is_empty() || pub_id.len() < 8 {
        return None;
    }
    const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let prefix = format!("{pkg_name}_").to_ascii_lowercase();
    let suffix = format!("__{pub_id}").to_ascii_lowercase();
    for root_hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for key in reg_keys(root_hive, PACKAGES) {
            let low = key.to_ascii_lowercase();
            if low.starts_with(&prefix) && low.ends_with(&suffix) {
                if let Some(dir) = reg_text(root_hive, &format!("{PACKAGES}\\{key}"), "PackageRootFolder") {
                    let p = PathBuf::from(dir);
                    if p.join("AppxManifest.xml").is_file() {
                        return Some(p);
                    }
                }
            }
        }
    }
    // Fallback: inspect `%ProgramFiles%\WindowsApps` for `<pkg_name>_*__<pub_id>` (handles packages
    // registered under machine-wide AppRepository without a per-user `Repository\Packages` entry,
    // such as `Microsoft.ScreenSketch` / Snipping Tool).
    if let Ok(pf) = std::env::var("ProgramFiles") {
        let apps_dir = PathBuf::from(pf).join("WindowsApps");
        if let Ok(rd) = std::fs::read_dir(apps_dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with(&prefix) && name.ends_with(&suffix) {
                    let p = entry.path();
                    if p.join("AppxManifest.xml").is_file() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

/// Load a high-DPI transparent icon directly from a packaged app's `AppxManifest.xml` directory.
fn package_icon_at(root: &Path, px: u32) -> Option<Pixels> {
    let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    for rel in [
        manifest_attr(&xml, "Square44x44Logo"),
        manifest_attr(&xml, "Square150x150Logo"),
        manifest_attr(&xml, "Logo"),
        manifest_elem(&xml, "Logo"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(file) = pick_logo_file(root, rel, px) {
            if let Ok(p) = image::load(&file.to_string_lossy(), px) {
                return Some(p);
            }
        }
    }
    None
}

/// Extract an explicit `.lnk` `IconLocation` path if it points to an existing `.ico`/`.png`/`.exe`.
pub fn shortcut_icon_path(lnk: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let mut idx = 0i32;
        link.GetIconLocation(&mut buf, &mut idx).ok()?;
        let raw = crate::util::text(&buf);
        if raw.is_empty() {
            return None;
        }
        let mut exp = vec![0u16; 4096];
        let n = ExpandEnvironmentStringsW(&HSTRING::from(&raw), Some(&mut exp));
        let path = if n > 0 && (n as usize) <= exp.len() { crate::util::text(&exp) } else { raw };
        Path::new(&path).is_file().then_some(path)
    }
}

/// Convenience alias returning a crisp `px`-pixel icon for any app ID, `.exe`, `.lnk`, or UWP AUMID.
pub fn icon_for_app(id: &str, px: i32) -> Option<Pixels> {
    icon(id, px)
}

fn manifest_attr<'a>(xml: &'a str, attr: &str) -> Option<&'a str> {
    let needle = format!("{attr}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')?;
    Some(&xml[start..start + end])
}

fn manifest_elem<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    Some(xml[start..start + end].trim())
}

/// Rank candidate PNG files for a UWP manifest logo asset, strongly preferring transparent
/// `altform-unplated` assets at or just above `px`.
fn pick_logo_file(root: &Path, rel: &str, px: u32) -> Option<PathBuf> {
    let rel_clean = rel.replace('/', "\\");
    let full = root.join(&rel_clean);
    let dir = full.parent()?;
    let stem = full.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let mut best: Option<(i32, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            continue;
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if name != stem && !name.starts_with(&format!("{stem}.")) {
            continue;
        }
        if name.contains("contrast-") || name.contains("lightunplated") {
            continue;
        }
        let unplated = name.contains("altform-unplated");
        let size = name
            .split(['.', '_'])
            .find_map(|tok| tok.strip_prefix("targetsize-").and_then(|n| n.parse::<u32>().ok()))
            .or_else(|| name.split(['.', '_']).find_map(|tok| tok.strip_prefix("scale-").and_then(|n| n.parse::<u32>().ok()).map(|s| 44 * s / 100)))
            .unwrap_or(44);
        let diff = if size >= px { (size - px) as i32 } else { ((px - size) * 3) as i32 };
        let score = if unplated { 1000 } else { 0 } - diff;
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, path));
        }
    }
    best.map(|(_, p)| p).or_else(|| full.is_file().then_some(full))
}

/// Read the clean display name from a packaged app's `AppxManifest.xml` (ignoring `ms-resource:` tokens).
pub fn package_display_name(id: &str) -> Option<String> {
    let root = package_root(id)?;
    let xml = std::fs::read_to_string(root.join("AppxManifest.xml")).ok()?;
    for cand in [manifest_elem(&xml, "DisplayName"), manifest_attr(&xml, "DisplayName")].into_iter().flatten() {
        let s = cand.trim();
        if !s.is_empty() && !s.starts_with("ms-resource:") && !s.starts_with('@') {
            return Some(s.to_string());
        }
    }
    None
}

/// Load a high-DPI transparent icon directly from a packaged app's `AppxManifest.xml`.
pub fn package_icon(id: &str, px: u32) -> Option<Pixels> {
    let root = package_root(id)?;
    package_icon_at(&root, px)
}
/// Is there an icon in this program? Some only give one to their windows.
pub fn has_icon(exe: &str) -> bool {
    unsafe { ExtractIconExW(&HSTRING::from(exe), -1, None, None, 0) > 0 }
}
/// The icon straight from the file it is in. The usual way leaves every icon it has touched in a
/// list of the shell's, at 256×256 and for as long as the process lives: 48 MB for all apps here.
fn drawn(it: &IShellItem, px: i32) -> Option<Pixels> {
    unsafe {
        let x: IExtractIconW = it.BindToHandler(None, &BHID_SFUIObject).ok()?;
        let (mut path, mut index, mut flags) = ([0u16; 1024], 0, 0);
        x.GetIconLocation(GIL_FORSHELL, &mut path, &mut index, &mut flags).ok()?;
        let mut h = HICON::default();
        if flags & GIL_NOTFILENAME == 0 {
            SHDefExtractIconW(PCWSTR(path.as_ptr()), index, 0, Some(&mut h), None, px as u32).ok().ok()?;
        } else {
            x.Extract(PCWSTR(path.as_ptr()), index as u32, Some(&mut h), None, px as u32).ok()?;
        }
        let p = image::from_hicon(h);
        let _ = DestroyIcon(h);
        p
    }
}
/// A small preview of a file: the picture itself, a page, a video frame, or else its icon.
pub fn preview(path: &str, px: i32) -> Option<Pixels> {
    unsafe {
        let f: IShellItemImageFactory = item(path).ok()?.cast().ok()?;
        let b = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_RESIZETOFIT).ok()?;
        let p = image::from_hbitmap(b);
        let _ = DeleteObject(b.into());
        p
    }
}
/// Open a file the way "Open with" does, in the program whose name has `part` in it. Newer versions of the Snipping
/// Tool take files in no other way.
fn open_with(path: &str, part: &str) -> bool {
    let (path, part) = (path.to_string(), part.to_string());
    // The handlers refuse to work on a thread that shares its objects with others.
    let own = std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let done = invoke(&path, &part).is_ok();
        if done {
            // Leaving at once would take the request along.
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        CoUninitialize();
        done
    });
    own.join().unwrap_or(false)
}
fn invoke(path: &str, part: &str) -> Result<()> {
    unsafe {
        let ext = path.rfind('.').map(|i| &path[i..]).unwrap_or_default();
        let all: IEnumAssocHandlers = SHAssocEnumHandlers(&HSTRING::from(ext), ASSOC_FILTER_NONE)?;
        loop {
            let (mut one, mut n) = ([None], 0);
            if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                return Err(E_FAIL.into());
            }
            let Some(h) = one[0].take() else { continue };
            if h.GetName().map(take).is_ok_and(|name| name.to_lowercase().contains(part)) {
                let data: IDataObject = item(path)?.BindToHandler(None, &BHID_DataObject)?;
                return h.Invoke(&data);
            }
        }
    }
}
/// Open a picture where it can be drawn on: in the Snipping Tool, or in whatever edits pictures here.
pub fn draw_on(path: &str) -> bool {
    unsafe {
        let snip = || -> Result<u32> {
            let m: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)?;
            let one: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item(path)?)?;
            m.ActivateForFile(w!("Microsoft.ScreenSketch_8wekyb3d8bbwe!App"), &one, w!("open"))
        };
        // `ActivateForFile` comes second: with some versions it reports success and nothing opens.
        open_with(path, "screensketch") || snip().is_ok() || crate::util::edit(path)
    }
}
/// What a program that sends notifications calls itself; empty if nobody knows.
pub fn sender_name(id: &str) -> String {
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    let own = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| reg_text(root, &key, "DisplayName"));
    own.filter(|n| !n.is_empty() && !n.starts_with("ms-resource:") && !n.starts_with('@')).or_else(|| unsafe { item(id).ok()?.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(take) }).unwrap_or_default()
}
/// The picture a program registered for its notifications, when it is no app Windows knows.
pub fn sender_icon(id: &str) -> Option<Pixels> {
    if let Some(p) = package_icon(id, 96) {
        return Some(image::trim(p));
    }
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    let raw = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| reg_text(root, &key, "IconUri"))?;
    let path = if raw.len() > 8 && raw[..8].eq_ignore_ascii_case("file:///") {
        raw[8..].replace('/', "\\")
    } else {
        raw
    };
    image::load(&path, 128).ok().map(image::trim)
}
fn steam_icon(app: &str, px: i32) -> Option<Pixels> {
    let root = PathBuf::from(reg_text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")?);
    let dir = root.join("appcache/librarycache").join(app);
    // Newer Steam keeps the square icon under a hashed name.
    let hashed = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "jpg") && p.file_stem().is_some_and(|s| s.len() == 40));
    let old = root.join(format!("appcache/librarycache/{app}_icon.jpg"));
    let file = hashed.or(old.exists().then_some(old));
    match file {
        Some(f) => image::load(&f.to_string_lossy(), px as u32).ok(),
        None => icon(&root.join("steam.exe").to_string_lossy().replace('/', "\\"), px),
    }
}

use std::sync::OnceLock;

/// Resolve the installed Snipping Tool (`Microsoft.ScreenSketch_*!App`) AUMID once and cache it
/// so screenshot toasts always display the authentic Snipping Tool icon instead of raw captures.
pub fn snipping_tool_id() -> Option<String> {
    static CACHED: OnceLock<Option<String>> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            const DEFAULT_AUMID: &str = "Microsoft.ScreenSketch_8wekyb3d8bbwe!App";
            if package_root(DEFAULT_AUMID).is_some() {
                return Some(DEFAULT_AUMID.to_string());
            }
            // Scan `%ProgramFiles%\WindowsApps` for any alternate publisher ScreenSketch package.
            if let Ok(pf) = std::env::var("ProgramFiles") {
                let apps_dir = PathBuf::from(pf).join("WindowsApps");
                for entry in std::fs::read_dir(apps_dir).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let low = name.to_ascii_lowercase();
                    if low.starts_with("microsoft.screensketch_") {
                        if let Some((_, pub_id)) = name.rsplit_once("__") {
                            let cand = format!("Microsoft.ScreenSketch_{pub_id}!App");
                            if entry.path().join("AppxManifest.xml").is_file() {
                                return Some(cand);
                            }
                        }
                    }
                }
            }
            // Final fallback: check `shell:AppsFolder` for a ScreenSketch entry.
            ensure_com();
            if item(DEFAULT_AUMID).is_ok() {
                return Some(DEFAULT_AUMID.to_string());
            }
            None
        })
        .clone()
}

/// Read the executable path registered for the user's default HTTPS browser (`UserChoice`).
fn default_https_browser_exe() -> Option<String> {
    let prog_id = reg_text(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoiceLatest\ProgId",
        "ProgId",
    )
    .or_else(|| {
        reg_text(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
            "ProgId",
        )
    })?;
    let prog_id = prog_id.trim();
    if prog_id.is_empty() {
        return None;
    }
    let sub = format!(r"Software\Classes\{prog_id}\shell\open\command");
    let cmd = reg_text(HKEY_CURRENT_USER, &sub, "")
        .or_else(|| reg_text(HKEY_LOCAL_MACHINE, &sub, ""))?;
    let exe = crate::startup::extract_command_exe(&cmd);
    (!exe.is_empty()).then_some(exe)
}

/// Match the user's default browser (or best installed browser: Brave, Edge, Chrome, Firefox,
/// Vivaldi, Arc, Opera, Zen) against `installed` so default Spaces resolve real installed apps
/// with 100% crisp icons instead of broken hardcoded IDs like `"MSEdge"`.
pub fn default_browser_id(installed: &[App]) -> Option<String> {
    default_browser_id_with_hint(installed, default_https_browser_exe().as_deref())
}

fn default_browser_id_with_hint(installed: &[App], hint_exe: Option<&str>) -> Option<String> {
    if let Some(exe) = hint_exe.filter(|s| !s.is_empty()) {
        let exe_norm = normalize_path(exe);
        if let Some(a) = installed.iter().find(|a| !a.target.is_empty() && normalize_path(&a.target) == exe_norm) {
            return Some(a.id.clone());
        }
        let stem = exe_stem(exe);
        if !stem.is_empty() {
            if let Some(a) = installed.iter().find(|a| !a.hidden_by_default && exe_stem(&a.target) == stem) {
                return Some(a.id.clone());
            }
        }
    }
    // Priority fallback across common desktop browsers installed on the PC.
    const BROWSER_STEMS: &[&str] = &["brave", "msedge", "chrome", "firefox", "zen", "arc", "vivaldi", "opera"];
    for wanted in BROWSER_STEMS {
        if let Some(a) = installed
            .iter()
            .find(|a| !a.hidden_by_default && exe_stem(&a.target) == *wanted)
        {
            return Some(a.id.clone());
        }
    }
    // Fallback by app ID / name when `target` is empty (e.g. Store/AUMID-only browser shortcut).
    const BROWSER_IDS: &[&str] = &["brave", "msedge", "chrome", "firefox"];
    for needle in BROWSER_IDS {
        if let Some(a) = installed.iter().find(|a| {
            !a.hidden_by_default
                && (a.id.to_ascii_lowercase().contains(needle) || a.name.to_ascii_lowercase().contains(needle))
        }) {
            return Some(a.id.clone());
        }
    }
    None
}

/// Launch an app or executable elevated (`runas` UAC prompt).
pub fn run_as_admin(target: &str) -> bool {
    if target.trim().is_empty() {
        return false;
    }
    launch(target, true)
}

/// Reveal an app's executable or install folder in File Explorer (`explorer.exe /select,...`).
pub fn open_location(target: &str) -> bool {
    let t = target.trim();
    if t.is_empty() {
        return false;
    }
    if t.contains(":\\") {
        let p = Path::new(t);
        if p.is_file() {
            crate::util::reveal(t);
            return true;
        }
        if p.is_dir() {
            return crate::util::open(t);
        }
        if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
            return crate::util::open(&parent.to_string_lossy());
        }
    }
    // Packaged app: open its `WindowsApps` install root if accessible.
    if let Some(root) = package_root(t) {
        if root.is_dir() {
            return crate::util::open(&root.to_string_lossy());
        }
    }
    // Start/AppsFolder shortcut: resolve its backing program path first.
    let (prog, _) = behind(t);
    if !prog.is_empty() {
        let p = Path::new(&prog);
        if p.is_file() {
            crate::util::reveal(&prog);
            return true;
        }
        if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
            return crate::util::open(&parent.to_string_lossy());
        }
    }
    // Steam game: reveal the Steam install folder if present.
    if let Some(app_id) = t.strip_prefix(STEAM) {
        if let Some(game) = steam().into_iter().find(|g| g.id.strip_prefix(STEAM) == Some(app_id)) {
            if !game.place.is_empty() && Path::new(&game.place).is_dir() {
                return crate::util::open(&game.place);
            }
        }
    }
    false
}

pub fn launch(id: &str, admin: bool) -> bool {
    if id.starts_with("steam:") {
        return crate::util::open(id);
    }
    let direct = id.contains(":\\");
    if admin && !direct {
        // Only a real program can be started as administrator.
        let (target, args) = behind(id);
        if !target.is_empty() {
            return crate::util::run(&target, &args, true);
        }
        return crate::util::run(&format!("shell:AppsFolder\\{id}"), "", true);
    }
    crate::util::run(&if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") }, "", admin)
}

/// Inspect a `.lnk` file on disk for its `System.AppUserModel.ID`, target `.exe`, and whether
/// its arguments designate a distinct profile/webapp rather than a plain app launch.
pub fn resolve_shortcut(lnk: &str) -> Option<Shortcut> {
    if lnk.is_empty() {
        return None;
    }
    unsafe {
        let i: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(lnk), None).ok()?;
        let mut target = prop(&i, &PKEY_Link_TargetParsingPath);
        if target.is_empty() {
            if let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
                if link.cast::<IPersistFile>().and_then(|pf| pf.Load(&HSTRING::from(lnk), STGM_READ)).is_ok() {
                    let mut buf = [0u16; 1024];
                    if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
                        target = crate::util::text(&buf);
                    }
                }
            }
        }
        let args = prop(&i, &PKEY_Link_Arguments);
        let mut id = prop(&i, &PKEY_AppUserModel_ID);
        if id.is_empty() {
            id = target.clone();
        }
        let file = i.GetDisplayName(SIGDN_FILESYSPATH).map(take).unwrap_or_else(|_| lnk.to_string());
        if id.is_empty() {
            id = file.clone();
        }
        let plain = !is_distinguishing_args(&target, &args);
        (!id.is_empty()).then_some(Shortcut {
            id,
            program: if plain { target } else { String::new() },
            file,
        })
    }
}

/// Normalize an app ID, AUMID, `.exe`, or `.lnk` into a canonical lowercase identity key.
pub fn canonical_app_id(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.to_ascii_lowercase().ends_with(".lnk") && Path::new(trimmed).is_file() {
        if let Some(s) = resolve_shortcut(trimmed) {
            if !s.program.is_empty() {
                if !s.id.is_empty() && !s.id.contains(":\\") {
                    return s.id.to_ascii_lowercase();
                }
                return normalize_path(&s.program);
            }
            return normalize_path(&s.file);
        }
    }
    if trimmed.contains(":\\") || trimmed.starts_with("\\\\") {
        normalize_path(trimmed)
    } else {
        trimmed.to_ascii_lowercase()
    }
}

/// Split a normalized Windows path into `(dir_with_trailing_slash, filename)`.
fn split_norm_path(path: &str) -> Option<(String, String)> {
    let norm = normalize_path(path);
    let idx = norm.rfind('\\')?;
    Some((norm[..=idx].to_string(), norm[idx + 1..].to_string()))
}

/// Strip a Velopack/Squirrel/versioned leaf directory (`\current\`, `\app-1.2.3\`, `\version-abc\`)
/// to get the stable install root folder (e.g. `c:\users\me\appdata\local\rustyfiles\`).
fn install_root(dir_with_slash: &str) -> Option<&str> {
    let trimmed = dir_with_slash.strip_suffix('\\')?;
    let (parent, leaf) = trimmed.rsplit_once('\\')?;
    let is_ver = leaf == "current"
        || leaf.starts_with("app-")
        || leaf.starts_with("version-")
        || (leaf.starts_with('v') && leaf.as_bytes().get(1).is_some_and(u8::is_ascii_digit));
    is_ver.then(|| &dir_with_slash[..=parent.len()])
}

/// Check if running executable `exe` belongs to an app/shortcut target `target` (exact match,
/// Squirrel/Velopack updater/versioned subfolder, or launcher-to-helper relationship).
fn exe_matches_target(exe: &str, target: &str) -> bool {
    if exe.is_empty() || target.is_empty() {
        return false;
    }
    let e = normalize_path(exe);
    let t = normalize_path(target);
    if e == t {
        return true;
    }
    let (Some((ed, en)), Some((td, tn))) = (split_norm_path(&e), split_norm_path(&t)) else {
        return false;
    };
    if ed.contains("\\steamapps\\") {
        return false;
    }
    // `...\App\Update.exe` or `...\App\App.exe` launching `...\App\app-1.2\App.exe` or `...\App\current\App.exe`.
    if (tn == "update.exe" || tn == en) && ed.starts_with(&td) {
        return true;
    }
    // Velopack / Squirrel / Roblox versioned directory swap: `...\App\current\app.exe` vs `...\App\app-2.0\app.exe`.
    if tn == en {
        if let (Some(er), Some(tr)) = (install_root(&ed), install_root(&td)) {
            if er == tr {
                return true;
            }
        }
        if let Some(tr) = install_root(&td) {
            if ed.starts_with(tr) {
                return true;
            }
        }
        if let Some(er) = install_root(&ed) {
            if td.starts_with(er) {
                return true;
            }
        }
    }
    // Helper further down the same install tree: `...\Steam.exe` -> `...\bin\cef\steamwebhelper.exe`.
    let own = tn
        .trim_end_matches(".exe")
        .trim_end_matches("launcher")
        .trim_end_matches(['.', '-', '_', ' ']);
    own.len() > 2 && en.starts_with(own) && ed.len() > td.len() && ed.starts_with(&td)
}

/// Extract `(package_name_lower, publisher_id_lower)` from a `WindowsApps\<Name>_<Ver>_<Arch>_<Res>_<Pub>\...` path.
fn windowsapps_pkg_parts(exe_norm: &str) -> Option<(&str, &str)> {
    let after = exe_norm.split("\\windowsapps\\").nth(1)?;
    let folder = after.split('\\').next()?;
    let (head, pub_id) = folder.rsplit_once("__")?;
    let name = head.split('_').next()?;
    (!name.is_empty() && pub_id.len() >= 8).then_some((name, pub_id))
}

fn aumid_matches_windowsapps(aumid: &str, pkg_name: &str, pub_id: &str) -> bool {
    let low = aumid.to_ascii_lowercase();
    let Some(family) = low.split('!').next() else { return false };
    family == format!("{pkg_name}_{pub_id}")
}

/// Return the exact existing pin string from `pins` if any pin corresponds to `candidate_ids`.
fn find_matching_pin(pins: &[String], shortcuts: &[Shortcut], candidate_ids: &[&str]) -> Option<String> {
    for pin in pins {
        let pn = normalize_path(pin);
        for &cand in candidate_ids {
            if cand.is_empty() {
                continue;
            }
            if pin.eq_ignore_ascii_case(cand) || pn == normalize_path(cand) {
                return Some(pin.clone());
            }
        }
        // If `pin` is a `.lnk` file path, compare via its `Shortcut` metadata.
        if let Some(s) = shortcuts.iter().find(|s| !s.file.is_empty() && normalize_path(&s.file) == pn) {
            for &cand in candidate_ids {
                if cand.is_empty() {
                    continue;
                }
                if s.id.eq_ignore_ascii_case(cand) || (!s.program.is_empty() && normalize_path(&s.program) == normalize_path(cand)) {
                    return Some(pin.clone());
                }
            }
        }
    }
    None
}

/// Match an open window `(aumid, exe)` to its existing taskbar pin or installed app ID so opening
/// ANY pinned app (Brave Nightly, rustyfiles, Antigravity, Office, Electron, Velopack, UWP) always
/// binds to its existing pinned icon and NEVER creates a duplicate button on the bar.
pub fn match_window_id(aumid: &str, exe: &str, pins: &[String], shortcuts: &[Shortcut], apps: &[(&str, &str)]) -> Option<String> {
    let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);

    // 1. Distinct browser profile / PWA taskbar shortcut (empty `program`, matching window AUMID).
    if !aumid.is_empty() {
        if let Some(s) = shortcuts
            .iter()
            .find(|s| same(&s.id, aumid) && s.program.is_empty() && !s.file.is_empty())
        {
            if let Some(p) = find_matching_pin(pins, shortcuts, &[&s.id, &s.file]) {
                return Some(p);
            }
            if !apps.iter().any(|a| same(a.0, aumid)) {
                return Some(s.file.clone());
            }
        }
    }

    // 2. Direct AUMID match against pins, shortcuts, or installed apps.
    if !aumid.is_empty() {
        if let Some(p) = find_matching_pin(pins, shortcuts, &[aumid]) {
            return Some(p);
        }
        if let Some(s) = shortcuts.iter().find(|s| same(&s.id, aumid)) {
            if let Some(p) = find_matching_pin(pins, shortcuts, &[&s.id, &s.program, &s.file]) {
                return Some(p);
            }
            if let Some(a) = apps.iter().find(|a| same(a.0, &s.id) || (!s.program.is_empty() && exe_matches_target(&s.program, a.1))) {
                return Some(a.0.to_string());
            }
            return Some(s.id.clone());
        }
        if let Some(a) = apps.iter().find(|a| same(a.0, aumid)) {
            if let Some(p) = find_matching_pin(pins, shortcuts, &[a.0, a.1]) {
                return Some(p);
            }
            return Some(a.0.to_string());
        }
    }

    if exe.is_empty() {
        return None;
    }

    let exe_norm = normalize_path(exe);

    // 3. File Explorer folder windows have no AUMID of their own.
    if exe_norm.ends_with("\\explorer.exe") {
        if let Some(p) = find_matching_pin(pins, shortcuts, &[lumo_core::tasks::EXPLORER, exe]) {
            return Some(p);
        }
        if let Some(a) = apps.iter().find(|a| same(a.0, lumo_core::tasks::EXPLORER)) {
            return Some(a.0.to_string());
        }
    }

    // 4. Direct exe match against pins (when a pin is stored directly as an `.exe` path).
    if let Some(p) = find_matching_pin(pins, shortcuts, &[exe]) {
        return Some(p);
    }

    // 5. Match against pinned taskbar `Shortcut`s (works immediately at startup even while `apps` is empty!).
    if let Some(s) = shortcuts.iter().find(|s| !s.program.is_empty() && exe_matches_target(exe, &s.program)) {
        if let Some(p) = find_matching_pin(pins, shortcuts, &[&s.id, &s.program, &s.file]) {
            return Some(p);
        }
        if let Some(a) = apps.iter().find(|a| same(a.0, &s.id) || exe_matches_target(exe, a.1)) {
            if let Some(p) = find_matching_pin(pins, shortcuts, &[a.0, a.1]) {
                return Some(p);
            }
            return Some(a.0.to_string());
        }
        return Some(s.id.clone());
    }

    // 6. Match against installed `apps` (exact target or Squirrel/Velopack/helper).
    if let Some(a) = apps.iter().find(|a| exe_matches_target(exe, a.1)) {
        if let Some(p) = find_matching_pin(pins, shortcuts, &[a.0, a.1]) {
            return Some(p);
        }
        return Some(a.0.to_string());
    }

    // 7. Packaged UWP / MSIX exe inside `WindowsApps\<Name>_<Ver>_...__<Pub>\...`.
    if let Some((pkg_name, pub_id)) = windowsapps_pkg_parts(&exe_norm) {
        if let Some(p) = pins.iter().find(|p| aumid_matches_windowsapps(p, pkg_name, pub_id)) {
            return Some(p.clone());
        }
        if let Some(s) = shortcuts.iter().find(|s| aumid_matches_windowsapps(&s.id, pkg_name, pub_id)) {
            return Some(find_matching_pin(pins, shortcuts, &[&s.id, &s.file]).unwrap_or_else(|| s.id.clone()));
        }
        if let Some(a) = apps.iter().find(|a| aumid_matches_windowsapps(a.0, pkg_name, pub_id)) {
            return Some(a.0.to_string());
        }
    }

    // 8. Check if any pin itself is an exe path in a Squirrel/Velopack/helper relation with `exe`.
    if let Some(p) = pins.iter().find(|p| p.contains(":\\") && exe_matches_target(exe, p)) {
        return Some(p.clone());
    }

    None
}

/// Convenience wrapper matching a live `wins::Win` against pins, taskbar shortcuts, and installed apps.
pub fn match_window_to_pin(win: &crate::wins::Win, pins: &[String], shortcuts: &[Shortcut], apps: &[App]) -> Option<String> {
    let pairs: Vec<(&str, &str)> = apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
    match_window_id(&win.aumid, &win.exe, pins, shortcuts, &pairs)
}

/// Canonicalize and deduplicate a list of pinned IDs so `.lnk`, `.exe`, and AUMID aliases for the
/// same app collapse into one canonical pin (preserving original order).
pub fn dedup_pins(pins: &[String], shortcuts: &[Shortcut], apps: &[App]) -> Vec<String> {
    let pairs: Vec<(&str, &str)> = apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
    let mut out: Vec<String> = Vec::with_capacity(pins.len());
    for pin in pins {
        let mapped = if let Some(s) = shortcuts
            .iter()
            .find(|s| s.id.eq_ignore_ascii_case(pin) || (!s.file.is_empty() && normalize_path(&s.file) == normalize_path(pin)))
        {
            if let Some(a) = pairs.iter().find(|a| a.0.eq_ignore_ascii_case(&s.id) || (!s.program.is_empty() && exe_matches_target(&s.program, a.1))) {
                a.0.to_string()
            } else if !s.program.is_empty() {
                s.id.clone()
            } else if !s.file.is_empty() && !pairs.is_empty() {
                s.file.clone()
            } else {
                pin.clone()
            }
        } else if pin.contains(":\\") {
            match_window_id("", pin, &out, shortcuts, &pairs).unwrap_or_else(|| pin.clone())
        } else if let Some(a) = pairs.iter().find(|a| a.0.eq_ignore_ascii_case(pin)) {
            a.0.to_string()
        } else {
            pin.clone()
        };
        if !out.iter().any(|existing| existing.eq_ignore_ascii_case(&mapped) || normalize_path(existing) == normalize_path(&mapped)) {
            out.push(mapped);
        }
    }
    out
}

/// What is pinned to the Windows taskbar, in its order.
pub fn taskbar_pins() -> Vec<Shortcut> {
    let blob = reg_bytes(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband", "Favorites").unwrap_or_default();
    let mut out: Vec<Shortcut> = vec![];
    let mut at = 0;
    // Records of: one byte, a length, an item id list. 0xFF ends them.
    while at + 5 <= blob.len() && blob[at] != 0xFF {
        let n = u32::from_le_bytes(blob[at + 1..at + 5].try_into().unwrap()) as usize;
        let Some(list) = blob.get(at + 5..at + 5 + n) else { break };
        if let Some(p) = pin(list) {
            if !out.iter().any(|o| o.id.eq_ignore_ascii_case(&p.id)) {
                out.push(p);
            }
        }
        at += 5 + n;
    }
    out
}
fn pin(list: &[u8]) -> Option<Shortcut> {
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    // Check the chain of lengths before letting the shell walk it.
    let mut at = 0;
    loop {
        let n = u16::from_le_bytes(list.get(at..at + 2)?.try_into().ok()?) as usize;
        if n == 0 {
            break;
        }
        if n < 2 {
            return None;
        }
        at += n;
    }
    unsafe {
        let i: IShellItem2 = SHCreateItemFromIDList(list.as_ptr() as *const ITEMIDLIST).ok()?;
        let mut target = prop(&i, &PKEY_Link_TargetParsingPath);
        let mut id = prop(&i, &PKEY_AppUserModel_ID);
        let args = prop(&i, &PKEY_Link_Arguments);
        let file = i.GetDisplayName(SIGDN_FILESYSPATH).map(take).unwrap_or_default();
        // Taskband PIDLs occasionally omit target/AUMID that the `.lnk` file on disk carries.
        if (target.is_empty() || id.is_empty()) && !file.is_empty() && file.to_ascii_lowercase().ends_with(".lnk") && Path::new(&file).is_file() {
            if let Some(disk) = resolve_shortcut(&file) {
                if target.is_empty() && !disk.program.is_empty() {
                    target = disk.program;
                }
                if id.is_empty() && !disk.id.is_empty() {
                    id = disk.id;
                }
            }
        }
        if id.is_empty() {
            id = target.clone();
        }
        if id.is_empty() {
            id = file.clone();
        }
        let plain = !is_distinguishing_args(&target, &args);
        (!id.is_empty()).then_some(Shortcut { id, program: if plain { target } else { String::new() }, file })
    }
}

/// Recently used documents, newest first: name and full path.
pub fn recent(max: usize) -> Vec<(String, String)> {
    let Some(dir) = std::env::var_os("APPDATA") else { return vec![] };
    let dir = PathBuf::from(dir).join(r"Microsoft\Windows\Recent");
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "lnk"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    let mut out: Vec<(String, String)> = vec![];
    for (_, p) in v.into_iter().take(max * 4) {
        if let Some(t) = link_target(&p.to_string_lossy()) {
            let path = Path::new(&t);
            // Do not wake a sleeping network share just to list it.
            if !t.starts_with("\\\\") && path.is_file() && !out.iter().any(|o| o.1 == t) {
                out.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), t));
            }
        }
        if out.len() == max {
            break;
        }
    }
    out
}
fn link_target(lnk: &str) -> Option<String> {
    unsafe {
        let i: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(lnk), None).ok()?;
        Some(prop(&i, &PKEY_Link_TargetParsingPath)).filter(|t| !t.is_empty())
    }
}

/// Put a shortcut to a program in a folder.
pub fn write_link(at: &Path, exe: &str, args: &str, about: &str) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetArguments(&HSTRING::from(args))?;
        l.SetDescription(&HSTRING::from(about))?;
        l.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
    }
}

enum Source {
    Dir(HANDLE),
    Reg(HKEY, HANDLE),
}
impl Source {
    fn dir(path: &Path, subtree: bool) -> Option<Source> {
        let h = unsafe { FindFirstChangeNotificationW(&HSTRING::from(path.as_os_str()), subtree, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME) }.ok()?;
        (!h.is_invalid()).then_some(Source::Dir(h))
    }
    fn reg(root: HKEY, path: &str) -> Option<Source> {
        unsafe {
            let mut key = HKEY::default();
            RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_NOTIFY | KEY_READ, &mut key).ok().ok()?;
            let Ok(event) = CreateEventW(None, false, false, None) else {
                let _ = RegCloseKey(key);
                return None;
            };
            let s = Source::Reg(key, event);
            s.arm().then_some(s)
        }
    }
    fn handle(&self) -> HANDLE {
        match *self {
            Source::Dir(h) | Source::Reg(_, h) => h,
        }
    }
    fn arm(&self) -> bool {
        unsafe {
            match *self {
                Source::Dir(h) => FindNextChangeNotification(h).is_ok(),
                Source::Reg(key, event) => RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_NAME, Some(event), true).is_ok(),
            }
        }
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            match *self {
                Source::Dir(h) => {
                    let _ = FindCloseChangeNotification(h);
                }
                Source::Reg(key, event) => {
                    // Cancel any pending notification on the key before closing its event handle.
                    let _ = RegCloseKey(key);
                    let _ = CloseHandle(event);
                }
            }
        }
    }
}

fn known_dir(id: &GUID) -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok().map(take).filter(|p| !p.is_empty()).map(PathBuf::from) }
}
fn steam_dirs() -> Vec<PathBuf> {
    steam_libs().into_iter().map(|l| l.join("steamapps")).filter(|d| d.is_dir()).take(8).collect()
}

fn wait_loop(mut sources: Vec<Source>, stop: Option<HANDLE>, post: Post<()>) {
    while !sources.is_empty() {
        let mut handles: Vec<HANDLE> = sources.iter().map(Source::handle).collect();
        if let Some(s) = stop {
            handles.push(s);
        }
        let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i >= sources.len() {
            break;
        }
        if !sources[i].arm() {
            sources.remove(i);
        }
        post(());
    }
}

/// Reports whenever apps are installed or removed; sleeps in between.
pub fn watch(post: Post<()>) {
    crate::util::thread("apps-watch", move || {
        let mut sources = vec![];
        for id in [&FOLDERID_StartMenu, &FOLDERID_CommonStartMenu] {
            if let Some(dir) = known_dir(id) {
                sources.extend(Source::dir(&dir, true));
            }
        }
        for dir in steam_dirs() {
            sources.extend(Source::dir(&dir, false));
        }
        const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
        for (root, path) in [(HKEY_CURRENT_USER, PACKAGES)].into_iter().chain(LISTS) {
            sources.extend(Source::reg(root, path));
        }
        wait_loop(sources, None, post);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_shortcut_with_arguments_does_not_own_the_program() {
        let a = |n: &str, t: &str| App { id: n.into(), name: n.into(), target: t.into(), ..Default::default() };
        let cmd = format!("{}\\system32\\cmd.exe", std::env::var("SystemRoot").unwrap());
        let v = own_targets(vec![
            (a("Build prompt", &cmd), "/k vsdevcmd".into()),
            (a("Mail", r"C:\B\brave.exe"), "--app=https://mail.example".into()),
            (a("Brave", r"C:\B\brave.exe"), "--source-shortcut-location=taskbar".into()),
            (a("Discord", r"C:\D\Update.exe"), "--processStart Discord.exe".into()),
        ]);
        assert_eq!(v.iter().map(|a| a.target.is_empty()).collect::<Vec<_>>(), [true, true, false, false]);
    }
    #[test]
    fn pinned_apps_match_windows_without_duplicates_even_before_catalog_loads() {
        let shortcuts = vec![
            Shortcut {
                id: "BraveNightly".into(),
                program: r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe".into(),
                file: r"C:\Pins\Brave Nightly.lnk".into(),
            },
            Shortcut {
                id: "velopack.rustyfiles".into(),
                program: r"C:\Users\Mauren\AppData\Local\rustyfiles\current\rustyfiles.exe".into(),
                file: r"C:\Pins\rustyfiles.lnk".into(),
            },
            Shortcut {
                id: "electron.app.Antigravity".into(),
                program: r"C:\Users\Mauren\AppData\Local\Programs\antigravity\Antigravity.exe".into(),
                file: r"C:\Pins\Antigravity.lnk".into(),
            },
            Shortcut {
                id: "ProtonPass_158qdr94jw63p!App".into(),
                program: String::new(),
                file: String::new(),
            },
            Shortcut {
                id: "Brave.Profile2".into(),
                program: String::new(),
                file: r"C:\Pins\Brave Profile 2.lnk".into(),
            },
        ];
        let pins: Vec<String> = shortcuts.iter().map(|s| s.id.clone()).collect();

        // Even with `apps = []` (lazy Start catalog not loaded yet!), all pinned windows bind cleanly:
        assert_eq!(
            match_window_id("BraveNightly", r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe", &pins, &shortcuts, &[]),
            Some("BraveNightly".into())
        );
        assert_eq!(
            match_window_id("", r"C:\Users\Mauren\AppData\Local\rustyfiles\current\rustyfiles.exe", &pins, &shortcuts, &[]),
            Some("velopack.rustyfiles".into())
        );
        // Velopack versioned folder swap (`app-1.2.3` vs `current`) still binds to the same pin!
        assert_eq!(
            match_window_id("", r"C:\Users\Mauren\AppData\Local\rustyfiles\app-1.2.3\rustyfiles.exe", &pins, &shortcuts, &[]),
            Some("velopack.rustyfiles".into())
        );
        assert_eq!(
            match_window_id("", r"c:\users\mauren\appdata\local\programs\antigravity\antigravity.exe", &pins, &shortcuts, &[]),
            Some("electron.app.Antigravity".into())
        );
        // UWP app matching via WindowsApps path even when window AUMID was missing:
        assert_eq!(
            match_window_id("", r"C:\Program Files\WindowsApps\ProtonPass_1.30.0.0_x64__158qdr94jw63p\ProtonPass.exe", &pins, &shortcuts, &[]),
            Some("ProtonPass_158qdr94jw63p!App".into())
        );
        // Browser profile with distinct args still binds to its own pin without colliding with BraveNightly:
        assert_eq!(
            match_window_id("Brave.Profile2", r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe", &pins, &shortcuts, &[]),
            Some("Brave.Profile2".into())
        );
        // Telemetry args are NOT distinguishing, while profile/app args ARE:
        assert!(!is_distinguishing_args(r"C:\Program Files\Brave\brave.exe", "--source-shortcut-location=taskbar"));
        assert!(is_distinguishing_args(r"C:\Program Files\Brave\brave.exe", r#"--profile-directory="Profile 2""#));
    }
    #[test]
    fn filters_irrelevant_utility_and_driver_shortcuts() {
        // Must hide driver/adapter installers, uninstallers, docs, scripts, reset tools.
        assert!(is_hidden_utility("Add a new dco-win virtual network adapter", "Microsoft.AutoGenerated.{1}", r"C:\Program Files\OpenVPN\bin\tapctl.exe"));
        assert!(is_hidden_utility("Add a new TAP-Windows6 virtual network adapter", "Microsoft.AutoGenerated.{2}", r"C:\Program Files\OpenVPN\bin\tapctl.exe"));
        assert!(is_hidden_utility("Uninstall App", "id", r"C:\App\unins000.exe"));
        assert!(is_hidden_utility("VLC media player - reset preferences and cache files", "Microsoft.AutoGenerated.{3}", r"C:\Program Files\VideoLAN\VLC\vlc.exe"));
        assert!(is_hidden_utility("OpenVPN Configuration File Directory", "id", r"C:\Program Files\OpenVPN\config"));
        assert!(is_hidden_utility("SDK Helper", "id", r"C:\SDK\setup_env.bat"));
        assert!(is_hidden_utility("Documentation", "id", "https://example.com/docs"));

        // Must NEVER hide real user apps or standard Windows tools.
        for (name, target) in [
            ("Brave Nightly", r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe"),
            ("Antigravity", r"C:\Users\Mauren\AppData\Local\Programs\antigravity\Antigravity.exe"),
            ("rustyfiles", r"C:\Users\Mauren\AppData\Local\rustyfiles\current\rustyfiles.exe"),
            ("OpenVPN GUI", r"C:\Program Files\OpenVPN\bin\openvpn-gui.exe"),
            ("VLC media player", r"C:\Program Files\VideoLAN\VLC\vlc.exe"),
            ("Visual Studio Code", r"C:\Program Files\Microsoft VS Code\Code.exe"),
            ("Command Prompt", r"C:\Windows\System32\cmd.exe"),
            ("Windows PowerShell", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            ("Task Manager", r"C:\Windows\System32\Taskmgr.exe"),
        ] {
            assert!(!is_hidden_utility(name, name, target), "{name} should remain visible");
        }

        // Hidden utilities stay hidden on casual 1-2 char queries, but remain findable on explicit search.
        let tap = App {
            id: "Microsoft.AutoGenerated.{2}".into(),
            name: "Add a new TAP-Windows6 virtual network adapter".into(),
            target: r"C:\Program Files\OpenVPN\bin\tapctl.exe".into(),
            hidden_by_default: true,
            ..Default::default()
        };
        assert!(!matches_explicit_hidden_query(&tap, ""));
        assert!(!matches_explicit_hidden_query(&tap, "ad"));
        assert!(!matches_explicit_hidden_query(&tap, "add"));
        assert!(matches_explicit_hidden_query(&tap, "tap"));
        assert!(matches_explicit_hidden_query(&tap, "tapctl"));
        assert!(matches_explicit_hidden_query(&tap, "virtual"));
    }
    #[test]
    fn programs_with_and_without_an_icon() {
        assert!(has_icon(&format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap())));
        assert!(!has_icon(&std::env::current_exe().unwrap().to_string_lossy()), "tests are built without one");
    }
    #[test]
    fn dir_watcher_hears_added_and_removed_shortcuts() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        use windows::Win32::System::Threading::SetEvent;
        let dir = std::env::temp_dir().join(format!("smooth-apps-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stop = unsafe { CreateEventW(None, true, false, None) }.unwrap();
        let stop_raw = stop.0 as isize;
        let (tx, rx) = channel();
        let (ready_tx, ready_rx) = channel();
        let watch_dir = dir.clone();
        let handle = std::thread::spawn(move || {
            let src = Source::dir(&watch_dir, true).unwrap();
            let _ = ready_tx.send(());
            wait_loop(
                vec![src],
                Some(HANDLE(stop_raw as _)),
                std::sync::Arc::new(move |()| {
                    let _ = tx.send(());
                }),
            );
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let file = dir.join("demo.lnk");
        std::fs::write(&file, b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "adding a shortcut notifies");
        while rx.try_recv().is_ok() {}
        std::fs::remove_file(&file).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "removing a shortcut notifies");
        unsafe {
            let _ = SetEvent(stop);
        }
        handle.join().unwrap();
        unsafe {
            let _ = CloseHandle(stop);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_shortcut_keeps_its_arguments() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let windows = std::env::var("SystemRoot").unwrap();
        let at = std::env::temp_dir().join(format!("smooth-arguments-{}.lnk", std::process::id()));
        write_link(&at, &format!(r"{windows}\System32\cmd.exe"), r#"/k dir "%SystemRoot%\Fonts""#, "").unwrap();
        let (target, args) = behind(&at.to_string_lossy());
        let _ = std::fs::remove_file(&at);
        assert_eq!(target.to_lowercase(), format!(r"{windows}\System32\cmd.exe").to_lowercase());
        assert_eq!(args, format!(r#"/k dir "{windows}\Fonts""#));
    }
    #[test]
    fn screen_sketch_package_icon_resolves_when_installed() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if package_root("Microsoft.ScreenSketch_8wekyb3d8bbwe!App").is_some() {
            let p = icon("Microsoft.ScreenSketch_8wekyb3d8bbwe!App", 64).expect("Snipping Tool icon");
            assert!(p.w >= 16 && p.h >= 16 && p.bgra.iter().any(|&b| b != 0));
            // Non-`!App` sub-AUMID must also resolve cleanly!
            let p2 = icon("Microsoft.ScreenSketch_8wekyb3d8bbwe!SnippingTool", 64).expect("Snipping Tool sub-AUMID icon");
            assert!(p2.w >= 16 && p2.h >= 16);
        }
    }
    #[test]
    fn manifest_attr_and_unplated_logo_selection() {
        let xml = r#"<uap:VisualElements Square44x44Logo="Assets\AppList.png" DisplayName="Demo" />"#;
        assert_eq!(manifest_attr(xml, "Square44x44Logo"), Some(r"Assets\AppList.png"));
        let dir = std::env::temp_dir().join(format!("smooth-pkg-logo-{}", std::process::id()));
        let assets = dir.join("Assets");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&assets).unwrap();
        for name in [
            "AppList.scale-200.png",
            "AppList.targetsize-48_altform-unplated.png",
            "AppList.targetsize-64_altform-lightunplated.png",
            "AppList.targetsize-96_altform-unplated.png",
            "AppList.targetsize-96_contrast-black.png",
        ] {
            std::fs::write(assets.join(name), b"png").unwrap();
        }
        let picked = pick_logo_file(&dir, r"Assets\AppList.png", 64).unwrap();
        assert_eq!(picked.file_name().unwrap().to_string_lossy(), "AppList.targetsize-96_altform-unplated.png");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn resolves_default_browser_from_hint_or_installed_fallback() {
        let installed = vec![
            App {
                id: "BraveNightly".into(),
                name: "Brave Nightly".into(),
                target: r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe".into(),
                ..Default::default()
            },
            App {
                id: "MSEdge".into(),
                name: "Microsoft Edge".into(),
                target: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
                ..Default::default()
            },
            App {
                id: "Chrome".into(),
                name: "Google Chrome".into(),
                target: r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
                ..Default::default()
            },
        ];
        // Exact exe hint selects user's default HTTPS browser.
        assert_eq!(
            default_browser_id_with_hint(&installed, Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe")).as_deref(),
            Some("Chrome")
        );
        // Without hint, prefers Brave -> Edge -> Chrome.
        assert_eq!(default_browser_id_with_hint(&installed, None).as_deref(), Some("BraveNightly"));
        assert_eq!(default_browser_id_with_hint(&installed[1..], None).as_deref(), Some("MSEdge"));
        assert_eq!(default_browser_id_with_hint(&[], None), None);
    }
    #[test]
    fn snipping_tool_id_matches_installed_package_when_present() {
        if package_root("Microsoft.ScreenSketch_8wekyb3d8bbwe!App").is_some() {
            let id = snipping_tool_id().expect("installed Snipping Tool ID");
            assert!(id.starts_with("Microsoft.ScreenSketch_") && id.ends_with("!App"), "{id}");
        }
    }
}
