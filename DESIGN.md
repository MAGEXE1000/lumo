# Smooth — Visual, Typography, Iconography, Motion & Craftsmanship Standard

> Matte Obsidian Surfaces · 8 Unified Flagship Themes · Material 3 Expressive Google Sans Flex · Authentic Coolicons v5 Vector Icons · Bottom-Up Spring Choreography · Mac-Style Icon-Anchored Window Morph · Single-Instance Strictly `< 20 MB` RAM

---

## 1. Design Philosophy (Zero AI Slop)

Smooth replaces the cluttered legacy Windows taskbar with a composed, matte-obsidian floating dock and workspace dashboard crafted for clarity, speed, and tactile physics:

1. **Pure Matte Depth & Relaxed Glass**: Deep obsidian surfaces (`#0D0D10`) paired with recessed inner bento containers (`#17171C`) and tactile control surfaces (`#25252C`–`#2F2F38`), backed by a gentle, relaxed wallpaper blur. Zero glossy white outlines, zero harsh edge glow, zero visual noise.
2. **8 Unified Flagship Themes (App-Wide Consistency)**: Every toggle (`Palette::toggle_colors(on)`), active tile, active border ring, taskbar indicator, slider highlight, unread badge, checkmark, and progress ring across the ENTIRE app derives strictly from the active `ColorTheme` + `accent` — never mixing hardcoded sky-blue on some controls and white on others.
   - **Themes**: `Pure black` *(default, `#38BDF8` sky accent)*, `Ocean`, `Sunset`, `Silk`, `Aurora`, `Forest`, `Pebbles` *(cool slate + ice-white `#E2E8F0` accent)*, `Ember`.
   - Every theme has both Dark and Light variants verified at `>= 4.5:1` contrast (`accent/solid` and `on_accent/accent`).
3. **Material 3 Expressive Typography (`Google Sans Flex`)**: Bundled zero-copy via DirectWrite in-memory font loader (`400`–`800` static weights, OFL-1.1) with automatic Windows system script fallback for CJK/Cyrillic/Emoji. Expressive hierarchy (`500 Medium` body, `600 SemiBold` controls/rows, `700 Bold` titles/pills/badges, `800 ExtraBold` hero clocks & page headers) with tabular numerals (`tnum`).
4. **100% Authentic Coolicons v5 Vector Iconography (`stroke-width = 2.0`)**: Every UI icon is rendered natively via Direct2D SVG cubic-bezier path geometry on a 24×24 viewbox with crisp round-cap, round-join strokes — zero legacy Segoe Fluent/MDL2 thin glyphs and zero emojis.
5. **Bottom-Up Spring Choreography & Mac-Style Physics**:
   - **Start Menu Morph**: Clicking the Start logo or pressing `Win` morphs Start upward directly from the **main center pill** (`Island::Pill`), with footer, bottom row of app tiles, top row of app tiles, and search bar staggering up in a cohesive bottom-up wave (`Entrance::tile` / `Entrance::search_bar`).
   - **Home (`Your Day`) Entrance**: Cards bounce upward from bottom (`Motion::card_enter()`) while **Memory** and **Storage** circular rings sweep smoothly from `0% -> live %` via DirectComposition `RingGauge` (`Motion::ring_load()`), never replaying on 1s background ticks.
   - **Card-Wide Hover Expansion**: Hovering ANYWHERE inside the Home **Timer** or **To-do** card smoothly expands it (`160 ms` leave hysteresis, zero title-only dead zones, zero flicker).
   - **Mac-Style Icon-Anchored Window Morph**: Opening, restoring, minimizing, and closing windows genie-glides (`scale 0.14 <-> 1.0`) directly out of / straight into the app's exact taskbar icon center (`WindowMorph`) paired with a tactile dock bounce (`play::icon_bounce`).

---

## 2. Flagship `Personalize` Suite & Customization

- **Grouped Personalize Sidebar (`Page::PERSONALIZE_GROUPS`)**:
  - `General` (Start with Windows, Language strip, Size, Motion, App open/close animation, Updates)
  - **Style**: `Look` (live desktop+bar+panel preview + 4×2 8-Theme grid + Dark/Light/Auto + Opacity), `Panels` (per-panel shape overrides via `PanelStyle`), `Bar` (edge, multi-monitor, auto-hide, movable/removable islands, idle pill mode), `Wallpaper` (6 native procedural presets — `Horizon`, `Dunes`, `Silk`, `Pebbles`, `Contours`, `Aurora` — with color dots and `"Put it back"` backup restore)
  - **Features**: `Music` (7 visual player layouts: `Original`, `Pebbles`, `Poster`, `Ink`, `Tinted cards`, `Vinyl`, `Mini`), `Notifications`, `Windows` (Switcher & Spaces), `Everyday` (Home widgets, Weather, Timer, Habits, Clipboard), `Shortcuts`
  - **This PC**: `Gaming`, `Privacy`, `About`
  - Sticky `Find a setting` live search pill filtering every setting across all pages.

---

## 3. Clean Notifications, Ambient Tints & Screenshot Toasts

- **Corner-Origin Bouncy Toasts**: Notifications pop cleanly out of their chosen corner/edge (`Glass::corner_pop_in`) and collapse back into it (`Glass::corner_collapse_out`), automatically shifting to the opposite side if Smooth's own bar or an open panel occupies that corner.
- **Buttonless Screenshot Toast**: Screenshots ALWAYS route to a standalone notification card (never hijacking the center bar pill) with NO extra `Copy`/`Show folder` button clutter — just crisp thumbnail/icon, clean title/subtitle, click-to-open body, and circular clockwise countdown `×` button.
- **Ambient App-Color Tinted Notification List**: Every card in Notifications paints a subtle left-to-right ambient color gradient tinted by its app/sender icon's dominant hue (`Bitmap::dominant_color()` -> `Painter::tinted_card`), with relative timestamps and `+N` stack badges with peeking stacked card lips.
- **Rich Sender Identity**: Standard apps show their crisp uncropped app icon big; messaging apps show the contact/group avatar big with the app icon in a circular bottom-right badge.

---

## 4. Platform Integrity & Shell Interactions

- **100% Real App Icons ALWAYS**: Multi-tier extraction (`IShellItemImageFactory` STA -> `.lnk` `IconLocation` -> `SHGetFileInfoW`/`ExtractIconExW` -> MSIX `AppxManifest` -> Steam `librarycache`) paired with a true LRU icon cache (`>= 240` browse slots, never wiping active grids, evicting cleanly on panel close).
- **Zero False-Positive Call Detection + Multi-PID Discord**: Strictly excludes virtual audio mixers, routers, voice changers, dictation tools, and DAWs (`VoxMix`, `Coda`, `Yapfast`, `Voicemeeter`, `Voicemod`, `VB-Cable`, `Sonar`, `NVIDIA Broadcast`, `OBS`, `Krisp`, `Wave Link`, etc.) while accurately detecting multi-PID calls (`Discord`, `Xbox Party`, `Teams`, `Zoom`, `WhatsApp`, `Telegram`, `Slack`).
- **Clean `In background` Tray**: Filters out Windows system privacy/mic/camera/location indicators (`explorer.exe uid=101`, `"2 apps are using your..."`) while preserving genuine user tray apps.
- **Working `Start with Windows` Toggles**: Persists and reads back HKCU Run, Startup Folder, UWP `StartupTask` (`State = 0/2` + `UserEnabledStartupOnce = 1`), and unelevated HKLM overrides cleanly without scrolling jumps.
- **Start Menu Drag-Only Grouping & Context Menus**: Drag any Start app onto the center ~55% of another app/group to create or join a folder, drag to outer edges to reorder, or pull outside an open group to ungroup (auto-dissolving 1-item groups). Right-click any app or folder for clean Smooth context menus (`Open`, `Run as administrator`, `Open file location`, `Pin/Unpin`, `Remove from group`, `Rename`/`Ungroup all`).
- **Auto-Detected Weather**: Automatically detects the user's town (`weather::fetch_or_detect`) out of the box when Weather is opened or enabled on the bar.
- **Spaces (`Win+Alt+1..9`)**: Selectable, runnable, editable, and deletable workspaces with `"Keep what's open"`, `keep_open` toggle, and 5 tiling layouts (`Free`, `Halves`, `Focus`, `Thirds`, `Grid`).
- **Standalone Timer vs Focus**: Timer offers quick presets (`1/5/10/15/25/45 min`), `+1m`/`-1m` adjustment, pause, reset, and cancel distinctly from Focus (DND session).

---

## 5. Zero-Compromise Craftsmanship & Attention-to-Detail Checklist

Every change, PR, or release wave in Smooth MUST pass EVERY gate below before sign-off — zero shortcuts, zero exceptions:

1. **Zero Legacy Branding**: Case-insensitive repo sweep (`crates/`, `setup/`, `DESIGN.md`, `README.md`, all 15 `lang/*.txt`) has **0** user-facing traces of legacy brand names (only the single backwards-compatible serde alias in `config.rs` and its unit test).
2. **100% Unified Theme & Contrast**: Every toggle, slider, active button, active border, badge, and ring derives from the active `ColorTheme` + `accent` with `>= 4.5:1` contrast in BOTH Dark and Light modes — never white-on-white or mismatched blue-vs-white controls.
3. **100% Real Icons**: `>= 98%` (target `100%`) of installed apps resolve real icons; icon LRU cache never wipes active Start/Spaces/Memory grids into gray letter tiles.
4. **Silky GPU Choreography**: Bottom-up staggered entrances (`Motion::card_enter()`), `0% -> target` `RingGauge` sweeps on Home open, card-wide Timer/To-do hover expansion with leave hysteresis, center-pill Start morph, corner-origin bouncy toasts, and Mac-style icon-anchored `WindowMorph` (`<= 2` concurrent, `.release()` on finish) — NEVER replaying entrance animations or resetting scroll on 1s background telemetry ticks.
5. **Zero False Positives & Real System Controls**: Audio mixers/dictation apps NEVER trigger calls; multi-PID Discord & Xbox Party calls DO trigger; Windows privacy tray icons NEVER appear in `In background`; `Start with Windows` toggles persist and read back cleanly; Weather auto-detects location out of the box.
6. **Zero Text Clipping & Full i18n**: **0** `does not fit` warnings across ALL Dark & Light `scale=1.5` renders; all 15 language catalogs pass `catalogs_are_whole` and `everything_has_a_translation`.
7. **Zero Compiler/Clippy Warnings & Full Test Pass**: `cargo clippy --workspace --all-targets -- -D warnings`, `setup/` clippy, and `cargo test --workspace` all exit `0`.
8. **Single-Instance & `< 20 MB` RAM Always**: Strictly `1` `smooth.exe` process under live `--try`, `WorkingSetPrivate < 20 MB` (target `~3–10 MB`), trimmed `PrivateBytes`, `--quit` leaves `0` processes and NO `crash.txt`, and `releases\smooth.exe` + `releases\Smooth-Setup.exe` match `releases\SHA256SUMS.txt` byte-for-byte.
