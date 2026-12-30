# Lumo — Repository Engineering & Craftsmanship Rules (`AGENTS.md`)

Every agent or contributor editing `C:\Users\Mauren\Documents\Smooth` MUST follow the **Lumo Design Law — Zero Slop Standard** in `docs/DESIGN.md` and the **Zero-Compromise Lumo Craftsmanship & Attention-to-Detail Standard** below on every change, with zero shortcuts.

> **Lumo Design Law (Summary — see `docs/DESIGN.md` for full rules)**: Preserve the calm, refined visual craft of **Home** and **Notifications** everywhere — matte obsidian/porcelain glass (`c.card`/`c.solid`), subtle `1px` hairlines (`c.line`), generous negative space, bold editorial typography, GPU-gliding `TabPill` under crisp D2D text for every segmented tab, vertical studio faders for audio, and unified `Motion` springs (0% idle GPU/CPU). **FORBIDDEN**: noisy multi-color 2×5 rainbow icon-box grids, neon outlines around every card, cramped/mismatched pills, duplicate redundant icons, or overlapping double-pill tab animations.

## Permanent Non-Negotiable Quality Gates

1. **Zero Legacy Branding**
   - Brand name is strictly **Lumo** across every UI string, Settings copy, doc, and all 15 `crates/core/src/lang/*.txt` catalogs.
   - A case-insensitive sweep for legacy product names across `crates/`, `docs/DESIGN.md`, `README.md`, `AGENTS.md`, and `.agents/` must return **0** user-facing matches (only the single backwards-compatible serde alias in `crates/core/src/config.rs` and its unit test).

2. **100% Unified Theme & Contrast Consistency**
   - All 8 flagship `ColorTheme` themes (`PureBlack`, `Ocean`, `Sunset`, `Silk`, `Aurora`, `Forest`, `Pebbles`, `Ember`) must style the **entire** app cohesively via `Palette::for_theme_with_accent` and `Palette::toggle_colors(on)`.
   - Every toggle, slider, active button, active border ring, taskbar indicator, unread badge, checkmark, and progress ring derives from `c.accent` / `c.on_accent` with `>= 4.5:1` contrast in BOTH Dark and Light modes. Never mix hardcoded blue on some controls with white on others.

3. **100% Real App Icons Always**
   - Never break the multi-tier icon resolver (`IShellItemImageFactory` STA -> `.lnk` `IconLocation` -> `SHGetFileInfoW`/`ExtractIconExW` -> MSIX `AppxManifest` -> Steam `librarycache`).
   - Keep the shell icon cache LRU-bounded (`>= 240` browse slots while Start/Spaces/Memory/Settings are open; never permanently cache `None` for valid installed apps; evict cleanly on panel close / `reclaim_memory()`).

4. **GPU-Composited Spring Choreography & Motion Physics**
   - All animations run on Windows DirectComposition (0% idle CPU):
     - **Start Menu**: morphs directly out of the main center pill (`Island::Pill`), with bottom-up staggered entrance (`Entrance::tile` / `Entrance::search_bar`).
     - **Home (`Your Day`)**: bottom-up staggered card bounce (`Motion::card_enter()`) + smooth `0% -> target` `RingGauge` sweep on Memory & Storage rings (`Motion::ring_load()`). Never replay entrances or reset `ScrollSpring` on 1s telemetry ticks.
     - **Card-Wide Hover Expansion**: Timer & To-do hover hit zones span their entire cards (`home_timer_rect` / `home_todo_rect`) with `160 ms` leave hysteresis so transitions never flicker.
     - **Mac-Style Icon-Anchored Window Morph**: `WindowMorph` (`<= 2` concurrent, `.release()` on finish) + `play::icon_bounce` anchored to exact taskbar icon centers on open, restore, minimize, and close.
     - **Corner-Origin Bouncy Toasts**: `Glass::corner_pop_in` / `Glass::corner_collapse_out` with opposite-side smart avoidance, buttonless screenshot toast (click opens, clockwise `×` countdown ring dismisses), and ambient dominant-color `tinted_card` notifications.

5. **Crisp Iconography, Drag-Only Start Grouping & Clean System Integration**
   - Use crisp rounded Coolicons v5 vector paths (`stroke-width = 2.0`) — zero emojis, zero legacy thin glyphs.
   - Start Menu grouping is drag-only (drag onto center ~55% of another app/group to group, outer edges to reorder, pull outside open group to ungroup with auto-dissolve for 1-item groups) plus full right-click context menus (`Menu::StartApp`, `Menu::StartGroupApp`, `Menu::StartGroup`).
   - Call detection strictly excludes audio mixers/routers/dictation/DAWs (`VoxMix`, `Coda`, `Yapfast`, `Voicemeeter`, `Voicemod`, `OBS`, etc.) while detecting multi-PID Discord, Xbox Party, Teams, Zoom, WhatsApp, Telegram, and Slack.
   - `In background` tray filters out Windows system privacy/mic/camera/location indicators (`explorer.exe uid=101`).
   - `Start with Windows` toggles persist and read back cleanly across HKCU Run, Startup Folder, UWP `StartupTask`, and unelevated HKLM overrides.
   - Weather auto-detects local town out of the box (`weather::fetch_or_detect`) and refreshes cleanly.
   - Settings `Look`, `Bar`, `Panels`, and `Music` previews react live with real GPU-composited sprites and detailed visual illustrations.

6. **Zero Clipping, Full 15-Language Parity, Zero Warnings & `< 20 MB` Single-Process RAM**
   - **0** `does not fit` warnings across ALL Dark and Light `scale=1.5` `--render` outputs, visually verified via image inspection.
   - Every `tr("...")` key exists across all 15 `crates/core/src/lang/*.txt` catalogs (`catalogs_are_whole` and `everything_has_a_translation` MUST pass).
   - `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` MUST exit `0` with **0 warnings / 0 failures**.
   - Live `releases\lumo.exe --try` (`SMOOTH_TEST=1`) MUST stay strictly **1 process** with `WorkingSetPrivate < 20 MB` (trimmed `PrivateBytes`), `--quit` leaving `0` processes and NO `crash.txt`, and standalone `releases\lumo.exe` matching `releases\SHA256SUMS.txt` byte-for-byte.

## Workspace Skill
Read `.agents/skills/smooth-craftsmanship/SKILL.md` before starting any UI, motion, platform, shell, or release task in this repository.
