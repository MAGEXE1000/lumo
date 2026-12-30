---
name: smooth-craftsmanship
description: Permanent zero-compromise visual, motion, platform, i18n, and < 20 MB single-process craftsmanship standard and verification checklist for Smooth (Rust + DirectComposition Windows 11 shell).
---

# Smooth Craftsmanship & Attention-to-Detail Standard

Load this skill whenever building, refining, reviewing, or shipping any feature in `C:\Users\Mauren\Documents\Smooth`. Always pair it with `DESIGN.md` and `AGENTS.md`.

## 1. Visual & Brand Discipline
- **100% Smooth Branding**: Never introduce or leave legacy product names in code, strings, docs, installer, or `lang/*.txt` (only the backwards-compatible serde alias in `crates/core/src/config.rs` and its unit test may remain).
- **8 Unified Flagship Themes**: Every interactive control across every surface — toggles (`Palette::toggle_colors(on)`), capsule sliders, active tiles, active border rings, taskbar indicators, unread badges, checkmarks, and progress rings — must follow the active `ColorTheme` (`PureBlack`, `Ocean`, `Sunset`, `Silk`, `Aurora`, `Forest`, `Pebbles`, `Ember`) + `accent` with `>= 4.5:1` contrast in both Dark and Light modes.
- **Crisp Coolicons v5 Vector Icons**: Rounded `24×24` Direct2D SVG geometry (`stroke-width = 2.0`), zero emojis, zero cramped glyphs.
- **Live Interactive Settings Previews**: `Look`, `Bar`, `Panels`, and `Music` in Personalize render detailed, reactive previews backed by compositor `Sprite`s and live topics.
- **Clean Notifications & Buttonless Screenshot Toast**:
  - Notifications list uses `ui.tinted_card(r, rad, st.sender_color(&n))` for left-to-right ambient color washes, relative `{} ago` timestamps, and `+N` stack badges with peeking stacked card lips.
  - Screenshot toasts route ONLY to standalone `Slot::Toast` with ZERO `Copy`/`Show folder` button clutter (click body opens screenshot; clockwise `×` countdown ring dismisses).

## 2. Motion & Choreography Rules (0% Idle CPU)
- **Start Menu**: Morphs upward from the main center pill (`Island::Pill`), staggered bottom-up (`Entrance::tile`, `Entrance::search_bar`).
- **Home (`Your Day`)**: Bottom-up staggered card bounce (`Motion::card_enter()`) + compositor `RingGauge` sweeping `0% -> target` on Memory & Storage (`Motion::ring_load()`). Never replay entrances or reset `ScrollSpring` on background 1s stats ticks.
- **Card-Wide Hover**: Timer and To-do expand when hovering ANYWHERE inside their full card rect (`home_timer_rect`, `home_todo_rect`) with `160 ms` leave hysteresis (zero title-only dead zones, zero flicker).
- **Mac-Style Icon-Anchored Window Morph**: `WindowMorph` (`<= 2` concurrent, `.release()` on finish) + `play::icon_bounce` anchored dead-on `(icon_rect.cx(), icon_rect.cy())` for open, restore, minimize, and close.
- **Corner-Origin Bouncy Toasts**: `Glass::corner_pop_in` / `Glass::corner_collapse_out` + opposite-side avoidance so toasts never collide with Smooth's bar or open panels.

## 3. Platform & Shell Reliability Rules
- **100% Real App Icons**: Multi-tier extraction (`IShellItemImageFactory` STA -> `.lnk` -> `SHGetFileInfoW`/`ExtractIconExW` -> MSIX -> Steam) + LRU icon cache (`>= 240` browse slots, never caching permanent `None` for valid installed apps, cleanly evicted on panel close).
- **Start Grouping & Context Menus**: Drag-only grouping (inner ~55% stacks onto app/group; outer edges reorder; pull outside open group ungroups & auto-dissolves 1-item groups, accounting for `body_scroll()`) + `Menu::StartApp`, `Menu::StartGroupApp`, `Menu::StartGroup`.
- **Zero False-Positive Calls & Clean Tray**: Exclude virtual audio mixers/dictation/DAWs (`VoxMix`, `Coda`, `Yapfast`, `Voicemeeter`, `Voicemod`, `OBS`, etc.); detect multi-PID Discord & Xbox Party; filter Windows `explorer.exe` privacy tray indicators from `In background`.
- **Working System Controls**: Verify `Start with Windows` toggles persist + read back cleanly; Weather auto-detects via `weather::fetch_or_detect`; Spaces are selectable, runnable, editable, and deletable; Timer (`1/5/10/15/25/45m`, `+1/-1`, Pause/Reset/Cancel) stays distinct from Focus.

## 4. Mandatory Verification Pipeline Before Sign-Off
Run EVERY check below (PowerShell 5.1 — use `;` and check `$LASTEXITCODE`, never `&&`):
1. **Lint**: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy --manifest-path setup/Cargo.toml --all-targets -- -D warnings` -> **0 warnings**.
2. **Tests & 15-Language i18n**: `cargo test --workspace` -> **0 failures** (`catalogs_are_whole` and `everything_has_a_translation` MUST pass).
3. **Zero Legacy Branding**: Case-insensitive sweep across `crates/`, `setup/`, `DESIGN.md`, `README.md`, `AGENTS.md`, `.agents/` -> **0** user-facing matches.
4. **Visual Inspection (`scale=1.5`)**: Render affected views in BOTH Dark & Light via `Start-Process releases\smooth.exe -ArgumentList @('--render', ...) -Wait -PassThru -NoNewWindow -RedirectStandardError ...` -> **0 `does not fit` warnings** and visually inspect PNGs.
5. **Single-Instance `< 20 MB` RAM & Release Integrity**: Build `cargo build --release` then `cargo build --release --manifest-path setup/Cargo.toml`; stop any running `smooth.exe` (`--quit`), copy to `releases\smooth.exe` and `releases\Smooth-Setup.exe`, verify SHA-256 matches `releases\SHA256SUMS.txt`, and verify live `--try` (`SMOOTH_TEST=1`) stays strictly `1` process with `WorkingSetPrivate < 20 MB` and clean `--quit` (`0` leftover processes, no `crash.txt`).
