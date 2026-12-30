//! Live pictures of other windows, drawn by the window manager on top of everything else in ours.
use smooth_shapes::{rect, Rect};
use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::*;
use windows_numerics::Matrix3x2;

type Shared = unsafe extern "system" fn(HWND, HWND, u32, *const DWM_THUMBNAIL_PROPERTIES, *mut c_void, *mut *mut c_void, *mut isize) -> HRESULT;

/// Not in the documentation, but what the system's own window switcher is made of. Without it
/// the pictures still work, only their corners are square.
fn shared() -> Option<Shared> {
    unsafe {
        let f = GetProcAddress(GetModuleHandleW(w!("dwmapi.dll")).ok()?, PCSTR(147 as _))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Shared>(f))
    }
}

struct Tree {
    dev: IDCompositionDesktopDevice,
    host: IDCompositionVisual2,
    _target: IDCompositionTarget,
}

impl Tree {
    fn new(win: HWND) -> Option<Tree> {
        unsafe {
            (|| -> Result<Tree> {
                let dev: IDCompositionDesktopDevice = DCompositionCreateDevice2(None)?;
                let _target = dev.CreateTargetForHwnd(win, true)?;
                let host = dev.CreateVisual()?;
                _target.SetRoot(&host)?;
                Ok(Tree { dev, host, _target })
            })()
            .ok()
        }
    }
    fn valid(&self) -> bool {
        unsafe {
            match self.dev.cast::<IDCompositionDevice>() {
                Ok(d) => d.CheckDeviceState().is_ok_and(|ok| ok.as_bool()),
                Err(_) => true,
            }
        }
    }
}

/// A live window preview target: `source` HWND fitted inside `at`, optionally clipped to `clip`
/// (in the same window pixel coordinates) so occluded flanking coverflow cards never paint over
/// a front card's border or selection ring, and optionally cropped in normalized source space
/// (`src_crop` in `0.0..=1.0`, `cover` scaling) for 60fps live video & stream viewports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumb {
    pub source: isize,
    pub at: Rect,
    pub clip: Option<Rect>,
    /// Corner radius in logical or pixel coordinates matching `at` (defaults to `9.0`).
    pub radius: f32,
    /// Optional normalized source-window crop `(x, y, w, h)` in `0.0..=1.0` (e.g. stripping
    /// browser tab/URL chrome so only the live video/stream plays inside `at`). `None` fits the
    /// whole source window (`contain`).
    pub src_crop: Option<Rect>,
    /// When `true` (default for `cropped()`), aspect-fills (`cover`) the cropped source into `at`
    /// with zero letterbox bars; when `false`, aspect-fits (`contain`) inside `at`.
    pub cover: bool,
}

impl Thumb {
    pub fn new(source: isize, at: Rect) -> Thumb {
        Thumb { source, at, clip: None, radius: 9.0, src_crop: None, cover: false }
    }
    pub fn clipped(source: isize, at: Rect, clip: Rect) -> Thumb {
        Thumb { source, at, clip: Some(clip), radius: 9.0, src_crop: None, cover: false }
    }
    /// Create a live rounded cropped thumbnail (`src_crop` normalized `0.0..=1.0`, aspect-filling
    /// `at` cleanly with zero letterbox bars) for 60fps Video & Discord/Yapfast Stream mini-players.
    pub fn cropped(source: isize, at: Rect, src_crop: Rect, radius: f32) -> Thumb {
        Thumb { source, at, clip: None, radius, src_crop: Some(src_crop), cover: true }
    }
    /// Builder helper to attach a normalized source crop (`0.0..=1.0`) and `cover` scaling flag.
    pub fn with_src_crop(mut self, src_crop: Option<Rect>, cover: bool) -> Thumb {
        self.src_crop = src_crop;
        self.cover = cover;
        self
    }
    /// Transform destination `at` / `clip` / `radius` while preserving `src_crop` and `cover`.
    pub fn map_rect(self, at: Rect, clip: Option<Rect>, radius: f32) -> Thumb {
        Thumb { at, clip, radius, ..self }
    }
}

pub struct Thumbs {
    win: HWND,
    tree: Option<Tree>,
    shown: Vec<Pic>,
    /// The last list applied on the current tree, including windows DWM refused to register.
    wanted: Vec<Thumb>,
}

struct Pic {
    source: isize,
    /// Native size of the source window in pixels, for in-place rescaling without re-registering.
    src_size: (f32, f32),
    /// The place it was given, its optional occlusion clip, source crop, and computed placement.
    at: Rect,
    clip_rect: Option<Rect>,
    src_crop: Option<Rect>,
    cover: bool,
    /// Destination origin of full-source `(0, 0)` (used as DComp visual `M31/M32` offset).
    origin: (f32, f32),
    /// Visible fitted destination rect inside `at` (before occlusion `clip_rect`).
    fills: Rect,
    /// Active source pixel bounds `[sl, st, sr, sb]` corresponding to `fills`.
    crop_px: [f32; 4],
    k: f32,
    id: isize,
    /// Only with rounded corners.
    page: Option<IDCompositionVisual2>,
    clip: Option<IDCompositionRectangleClip>,
}

/// Convert an optional normalized source crop (`0.0..=1.0`) into clamped source pixel bounds
/// `[left, top, right, bottom]` guaranteed to span at least `1×1` inside `(0..src.0, 0..src.1)`.
fn resolve_src_crop(src: (f32, f32), src_crop: Option<Rect>) -> [f32; 4] {
    let (sw, sh) = (src.0.max(1.0), src.1.max(1.0));
    let Some(c) = src_crop else {
        return [0.0, 0.0, sw, sh];
    };
    let x0 = (c.x.clamp(0.0, 1.0) * sw).floor().clamp(0.0, (sw - 1.0).max(0.0));
    let y0 = (c.y.clamp(0.0, 1.0) * sh).floor().clamp(0.0, (sh - 1.0).max(0.0));
    let x1 = ((c.x + c.w.max(0.0)).clamp(0.0, 1.0) * sw).ceil().clamp((x0 + 1.0).min(sw), sw);
    let y1 = ((c.y + c.h.max(0.0)).clamp(0.0, 1.0) * sh).ceil().clamp((y0 + 1.0).min(sh), sh);
    [x0, y0, x1, y1]
}

/// Fit or aspect-fill (`cover`) the cropped region of `src` inside `at`.
/// Returns `(scale, origin_xy_of_full_src_0_0, visible_fills_rect, effective_crop_px)`.
fn fit_cropped(src: (f32, f32), at: Rect, src_crop: Option<Rect>, cover: bool) -> (f32, (f32, f32), Rect, [f32; 4]) {
    let mut c = resolve_src_crop(src, src_crop);
    let cw = (c[2] - c[0]).max(1.0);
    let ch = (c[3] - c[1]).max(1.0);
    if cover && at.w > 0.5 && at.h > 0.5 {
        // Aspect-fill: center-crop excess source pixels so the live video fills `at` edge-to-edge!
        let k = (at.w / cw).max(at.h / ch);
        let vis_w = (at.w / k).min(cw);
        let vis_h = (at.h / k).min(ch);
        let cx = (c[0] + c[2]) * 0.5;
        let cy = (c[1] + c[3]) * 0.5;
        c = [
            (cx - vis_w * 0.5).clamp(0.0, src.0),
            (cy - vis_h * 0.5).clamp(0.0, src.1),
            (cx + vis_w * 0.5).clamp(0.0, src.0),
            (cy + vis_h * 0.5).clamp(0.0, src.1),
        ];
        let fills = rect(at.x.round(), at.y.round(), at.w.round(), at.h.round());
        // Full source pixel `(c[0], c[1])` maps directly to `(fills.x, fills.y)`.
        let origin = (fills.x - c[0] * k, fills.y - c[1] * k);
        (k, origin, fills, c)
    } else {
        // Aspect-fit (contain): preserves original uncropped coverflow & window preview behavior.
        let k = (at.w / cw).min(at.h / ch).min(1.0);
        let q = at.center((cw * k).round(), (ch * k).round());
        let fills = rect(q.x.round(), q.y.round(), q.w, q.h);
        let origin = (fills.x - c[0] * k, fills.y - c[1] * k);
        (k, origin, fills, c)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ClipBox {
    /// Source-pixel rectangle `[left, top, right, bottom]` inside `(0..src.0, 0..src.1)`.
    src: [f32; 4],
    /// Destination-pixel rectangle for plain DWM fallback.
    dst: Rect,
    /// Rounded corner radii (in source pixels) for `[TL, TR, BR, BL]`.
    radii: [f32; 4],
}

/// Intersect the fitted thumbnail rect `fills` with an optional occlusion `clip` rect, returning
/// source-space bounds (relative to the full source window, honoring `crop_px`), destination-space
/// bounds, and per-corner radii (square on clipped edges).
fn compute_clip(src_size: (f32, f32), crop_px: [f32; 4], fills: Rect, k: f32, clip: Option<Rect>, radius: f32) -> ClipBox {
    let inv_k = 1.0 / k.max(0.001);
    let (vl, vt, vr, vb) = match clip {
        Some(c) => (fills.x.max(c.x), fills.y.max(c.y), fills.right().min(c.right()), fills.bottom().min(c.bottom())),
        None => (fills.x, fills.y, fills.right(), fills.bottom()),
    };
    let vr = vr.max(vl);
    let vb = vb.max(vt);
    let sl = (crop_px[0] + (vl - fills.x) * inv_k).clamp(0.0, src_size.0);
    let st = (crop_px[1] + (vt - fills.y) * inv_k).clamp(0.0, src_size.1);
    let sr = (crop_px[0] + (vr - fills.x) * inv_k).clamp(sl, src_size.0);
    let sb = (crop_px[1] + (vb - fills.y) * inv_k).clamp(st, src_size.1);
    let q = radius * inv_k;
    let cut_l = vl > fills.x + 0.5;
    let cut_t = vt > fills.y + 0.5;
    let cut_r = vr < fills.right() - 0.5;
    let cut_b = vb < fills.bottom() - 0.5;
    let tl = if cut_l || cut_t { 0.0 } else { q };
    let tr = if cut_r || cut_t { 0.0 } else { q };
    let br = if cut_r || cut_b { 0.0 } else { q };
    let bl = if cut_l || cut_b { 0.0 } else { q };
    ClipBox { src: [sl, st, sr, sb], dst: rect(vl, vt, vr - vl, vb - vt), radii: [tl, tr, br, bl] }
}

/// DirectComposition `AddVisual(visual, INSERT_ABOVE_TOP, None)` places each successive child at
/// the TOP of the z-order so back-to-front lists layer the selected coverflow card in front.
const INSERT_ABOVE_TOP: bool = true;

#[derive(Debug, PartialEq)]
enum Recovery {
    /// Committed cleanly, or nothing needed DirectComposition.
    Done,
    /// Device failed on first try: drop it, build a fresh one, and try rounded thumbnails again.
    Rebuild,
    /// Still failing after a rebuild: drop it and fall back to plain DWM thumbnails.
    Plain,
}

fn after_commit(ok: bool, rebuilt: bool) -> Recovery {
    if ok {
        Recovery::Done
    } else if !rebuilt {
        Recovery::Rebuild
    } else {
        Recovery::Plain
    }
}

fn settled(tree_valid: bool, wanted: &[Thumb], list: &[Thumb]) -> bool {
    tree_valid && wanted == list
}

impl Thumbs {
    pub fn new(win: isize) -> Thumbs {
        Thumbs { win: HWND(win as _), tree: None, shown: vec![], wanted: vec![] }
    }
    /// Whether the composition device, if created, is still valid.
    pub fn healthy(&self) -> bool {
        self.tree.as_ref().is_none_or(Tree::valid)
    }
    fn tree(&mut self) -> Option<&Tree> {
        if !self.healthy() {
            self.tree = None;
        }
        if self.tree.is_none() {
            self.tree = Tree::new(self.win);
        }
        self.tree.as_ref()
    }
    /// Whether this exact list has already been applied on a healthy device.
    pub fn shows(&self, list: &[Thumb]) -> bool {
        settled(self.healthy(), &self.wanted, list)
    }
    /// Drop the composition device so the next preview builds a fresh one after a display or DWM reset.
    pub fn recover(&mut self) {
        self.clear();
        self.tree = None;
    }
    /// Release the DirectComposition thumbnail device when idle to keep process memory lean.
    pub fn release_device(&mut self) {
        self.clear();
        self.tree = None;
    }
    /// Show exactly these windows at these places, in pixels of our window. Each is fitted inside its place.
    pub fn show(&mut self, list: &[Thumb], radius: f32) {
        if !self.healthy() {
            self.recover();
        }
        if self.wanted == list {
            return;
        }
        self.apply(list, radius, true);
        let mut rebuilt = false;
        loop {
            let ok = self.tree.as_ref().is_none_or(|t| unsafe { t.dev.Commit() }.is_ok());
            match after_commit(ok, rebuilt) {
                Recovery::Done => break,
                Recovery::Rebuild => {
                    rebuilt = true;
                    self.recover();
                    self.apply(list, radius, true);
                }
                Recovery::Plain => {
                    self.recover();
                    self.apply(list, radius, false);
                    break;
                }
            }
        }
        self.wanted.clear();
        self.wanted.extend_from_slice(list);
    }
    fn apply(&mut self, list: &[Thumb], radius: f32, rounded: bool) {
        let mut old = std::mem::take(&mut self.shown);
        for item in list {
            let rad = if item.radius > 0.0 { item.radius } else { radius };
            // Reuse existing DWM thumbnail even when its coverflow slot scales, moves, or clips,
            // preventing blink/flicker on selection changes.
            let pic = match old.iter().position(|p| p.source == item.source) {
                Some(i) => {
                    let p = old.remove(i).fit(item.at, item.clip, item.src_crop, item.cover, rad);
                    // Preserve back-to-front z-order so the last (selected) coverflow card renders ON TOP.
                    if let (Some(v), Some(t)) = (&p.page, &self.tree) {
                        unsafe {
                            let _ = t.host.RemoveVisual(v);
                            let _ = t.host.AddVisual(v, INSERT_ABOVE_TOP, None);
                        }
                    }
                    Some(p)
                }
                None => self.add(*item, rad, rounded),
            };
            self.shown.extend(pic);
        }
        for p in old {
            self.drop_pic(p);
        }
    }
    /// Whether any of these windows is on show.
    pub fn any(&self, list: &[Thumb]) -> bool {
        self.shown.iter().any(|p| list.iter().any(|l| l.source == p.source))
    }
    pub fn clear(&mut self) {
        self.wanted.clear();
        if self.shown.is_empty() {
            if !self.healthy() {
                self.tree = None;
            }
            return;
        }
        for p in std::mem::take(&mut self.shown) {
            self.drop_pic(p);
        }
        if let Some(t) = &self.tree {
            if !t.valid() || unsafe { t.dev.Commit() }.is_err() {
                self.tree = None;
            }
        }
    }
    fn drop_pic(&self, p: Pic) {
        unsafe {
            let _ = DwmUnregisterThumbnail(p.id);
            if let (Some(v), Some(t)) = (p.page, &self.tree) {
                let _ = t.host.RemoveVisual(&v);
            }
        }
    }
    fn add(&mut self, item: Thumb, radius: f32, rounded: bool) -> Option<Pic> {
        let win = self.win;
        let source = HWND(item.source as _);
        unsafe {
            let plain = DwmRegisterThumbnail(win, source).ok()?;
            let size = DwmQueryThumbnailSourceSize(plain).unwrap_or_default();
            if size.cx <= 0 || size.cy <= 0 {
                let _ = DwmUnregisterThumbnail(plain);
                return None;
            }
            let src_size = (size.cx as f32, size.cy as f32);
            let (k, origin, fills, crop_px) = fit_cropped(src_size, item.at, item.src_crop, item.cover);
            let cbox = compute_clip(src_size, crop_px, fills, k, item.clip, radius);
            let whole = RECT { left: 0, top: 0, right: size.cx, bottom: size.cy };
            if rounded {
                if let (Some(f), Some(t)) = (shared(), self.tree()) {
                    const ENABLE_3D: u32 = 0x400_0000;
                    let p = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | ENABLE_3D,
                        rcDestination: whole,
                        rcSource: whole,
                        opacity: 255,
                        fVisible: true.into(),
                        ..Default::default()
                    };
                    let (mut v, mut id) = (std::ptr::null_mut(), 0isize);
                    if f(win, source, 2, &p, t.dev.as_raw(), &mut v, &mut id).is_ok() && !v.is_null() {
                        let v = IUnknown::from_raw(v);
                        if let Ok((page, clip)) = place(t, &v, origin, k, cbox) {
                            let _ = DwmUnregisterThumbnail(plain);
                            return Some(Pic {
                                source: item.source,
                                src_size,
                                at: item.at,
                                clip_rect: item.clip,
                                src_crop: item.src_crop,
                                cover: item.cover,
                                origin,
                                fills,
                                crop_px,
                                k,
                                id,
                                page: Some(page),
                                clip: Some(clip),
                            });
                        }
                        let _ = DwmUnregisterThumbnail(id);
                    }
                }
            }
            let p = Pic {
                source: item.source,
                src_size,
                at: item.at,
                clip_rect: item.clip,
                src_crop: item.src_crop,
                cover: item.cover,
                origin,
                fills,
                crop_px,
                k,
                id: plain,
                page: None,
                clip: None,
            };
            p.put(radius);
            Some(p)
        }
    }
}

impl Pic {
    fn fit(mut self, at: Rect, clip_rect: Option<Rect>, src_crop: Option<Rect>, cover: bool, radius: f32) -> Pic {
        let same_shape = (self.at.w - at.w).abs() < 1.5
            && (self.at.h - at.h).abs() < 1.5
            && self.src_crop == src_crop
            && self.cover == cover;
        if same_shape {
            let dx = at.x - self.at.x;
            let dy = at.y - self.at.y;
            self.fills = self.fills.offset(dx, dy);
            self.origin = (self.origin.0 + dx, self.origin.1 + dy);
            self.at = at;
        } else {
            let (k, origin, fills, crop_px) = fit_cropped(self.src_size, at, src_crop, cover);
            self.k = k;
            self.origin = origin;
            self.fills = fills;
            self.crop_px = crop_px;
            self.at = at;
            self.src_crop = src_crop;
            self.cover = cover;
        }
        self.clip_rect = clip_rect;
        if let Some(clip) = &self.clip {
            let cbox = compute_clip(self.src_size, self.crop_px, self.fills, self.k, self.clip_rect, radius);
            let _ = apply_clip(clip, cbox);
        }
        self.put(radius);
        self
    }
    fn put(&self, radius: f32) {
        unsafe {
            let _ = match &self.page {
                Some(v) => v.SetTransform2(&Matrix3x2 { M11: self.k, M12: 0.0, M21: 0.0, M22: self.k, M31: self.origin.0, M32: self.origin.1 }),
                None => {
                    let cbox = compute_clip(self.src_size, self.crop_px, self.fills, self.k, self.clip_rect, radius);
                    let visible = cbox.dst.w >= 1.0 && cbox.dst.h >= 1.0 && cbox.src[2] > cbox.src[0] && cbox.src[3] > cbox.src[1];
                    let to = RECT {
                        left: cbox.dst.x.round() as i32,
                        top: cbox.dst.y.round() as i32,
                        right: cbox.dst.right().round() as i32,
                        bottom: cbox.dst.bottom().round() as i32,
                    };
                    let from = RECT {
                        left: cbox.src[0].round() as i32,
                        top: cbox.src[1].round() as i32,
                        right: cbox.src[2].round() as i32,
                        bottom: cbox.src[3].round() as i32,
                    };
                    let p = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE,
                        rcDestination: to,
                        rcSource: from,
                        fVisible: visible.into(),
                        ..Default::default()
                    };
                    DwmUpdateThumbnailProperties(self.id, &p)
                }
            };
        }
    }
}

fn apply_clip(clip: &IDCompositionRectangleClip, cbox: ClipBox) -> Result<()> {
    unsafe {
        clip.SetLeft2(cbox.src[0])?;
        clip.SetTop2(cbox.src[1])?;
        clip.SetRight2(cbox.src[2])?;
        clip.SetBottom2(cbox.src[3])?;
        let [tl, tr, br, bl] = cbox.radii;
        clip.SetTopLeftRadiusX2(tl)?;
        clip.SetTopLeftRadiusY2(tl)?;
        clip.SetTopRightRadiusX2(tr)?;
        clip.SetTopRightRadiusY2(tr)?;
        clip.SetBottomRightRadiusX2(br)?;
        clip.SetBottomRightRadiusY2(br)?;
        clip.SetBottomLeftRadiusX2(bl)?;
        clip.SetBottomLeftRadiusY2(bl)?;
        Ok(())
    }
}

fn place(t: &Tree, v: &IUnknown, origin: (f32, f32), k: f32, cbox: ClipBox) -> Result<(IDCompositionVisual2, IDCompositionRectangleClip)> {
    unsafe {
        let v: IDCompositionVisual2 = v.cast()?;
        let clip = t.dev.CreateRectangleClip()?;
        apply_clip(&clip, cbox)?;
        let page = t.dev.CreateVisual()?;
        page.SetTransform2(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: origin.0, M32: origin.1 })?;
        page.SetClip(&clip)?;
        page.AddVisual(&v, INSERT_ABOVE_TOP, None)?;
        t.host.AddVisual(&page, INSERT_ABOVE_TOP, None)?;
        Ok((page, clip))
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_failure_rebuilds_once_then_falls_back_to_plain() {
        assert_eq!(after_commit(true, false), Recovery::Done);
        assert_eq!(after_commit(true, true), Recovery::Done);
        assert_eq!(after_commit(false, false), Recovery::Rebuild);
        assert_eq!(after_commit(false, true), Recovery::Plain);
    }

    #[test]
    fn settled_list_requires_a_healthy_device_and_matching_targets() {
        let a = [Thumb::new(1, rect(0.0, 0.0, 100.0, 60.0))];
        let b = [Thumb::new(2, rect(0.0, 0.0, 100.0, 60.0))];
        let a_clip = [Thumb::clipped(1, rect(0.0, 0.0, 100.0, 60.0), rect(0.0, 0.0, 50.0, 60.0))];
        assert!(settled(true, &a, &a));
        assert!(!settled(false, &a, &a), "a lost device must rebuild even for the same list");
        assert!(!settled(true, &a, &b));
        assert!(!settled(true, &a, &a_clip), "a clip change must re-apply thumbnails");
        assert!(!settled(true, &[], &a));
    }

    #[test]
    fn coverflow_layers_front_last_and_rescales_in_place() {
        const { assert!(INSERT_ABOVE_TOP, "AddVisual(_, true, None) puts the last card on top") };
        let (k1, _, r1, _) = fit_cropped((1600.0, 1000.0), rect(10.0, 20.0, 260.0, 162.5), None, false);
        let (k2, _, r2, _) = fit_cropped((1600.0, 1000.0), rect(100.0, 10.0, 400.0, 250.0), None, false);
        assert!(k2 > k1 && r2.w > r1.w && r2.h > r1.h);
        assert!(r2.x >= 100.0 && r2.right() <= 500.0 && r2.y >= 10.0 && r2.bottom() <= 260.0);
    }

    #[test]
    fn occlusion_clip_crops_overlapping_side_and_squares_only_clipped_corners() {
        let src = (1600.0, 1000.0);
        let at = rect(100.0, 40.0, 320.0, 200.0);
        let (k, _, fills, crop) = fit_cropped(src, at, None, false);
        assert!((k - 0.2).abs() < 1e-4);

        // Unclipped center card keeps full source and all 4 rounded corners.
        let full = compute_clip(src, crop, fills, k, None, 9.0);
        assert_eq!(full.src, [0.0, 0.0, 1600.0, 1000.0]);
        assert!(full.radii.iter().all(|&r| r > 40.0));

        // Left flanking card clipped on the right at x=260: right half occluded, left corners stay rounded.
        let left = compute_clip(src, crop, fills, k, Some(rect(100.0, 40.0, 160.0, 200.0)), 9.0);
        assert!((left.src[0] - 0.0).abs() < 1e-3);
        assert!((left.src[2] - 800.0).abs() < 1e-2);
        assert_eq!(left.dst, rect(100.0, 40.0, 160.0, 200.0));
        assert!(left.radii[0] > 40.0 && left.radii[3] > 40.0, "TL/BL stay rounded");
        assert_eq!((left.radii[1], left.radii[2]), (0.0, 0.0), "TR/BR square on clipped edge");

        // Right flanking card clipped on the left at x=260: left half occluded, right corners stay rounded.
        let right = compute_clip(src, crop, fills, k, Some(rect(260.0, 40.0, 160.0, 200.0)), 9.0);
        assert!((right.src[0] - 800.0).abs() < 1e-2);
        assert!((right.src[2] - 1600.0).abs() < 1e-2);
        assert_eq!((right.radii[0], right.radii[3]), (0.0, 0.0), "TL/BL square on clipped edge");
        assert!(right.radii[1] > 40.0 && right.radii[2] > 40.0, "TR/BR stay rounded");

        // Completely occluded card yields empty rect.
        let empty = compute_clip(src, crop, fills, k, Some(rect(100.0, 40.0, 0.0, 200.0)), 9.0);
        assert_eq!(empty.dst.w, 0.0);
        assert_eq!(empty.src[0], empty.src[2]);
    }

    #[test]
    fn normalized_src_crop_strips_browser_chrome_and_covers_16_by_9_viewport() {
        let src = (1920.0, 1080.0);
        // Strip top 10% browser tabs/URL bar & slight margins; target 16:9 mini-player viewport.
        let crop_norm = rect(0.0, 0.10, 1.0, 0.90);
        let at = rect(18.0, 46.0, 324.0, 184.0);
        let (k, origin, fills, crop_px) = fit_cropped(src, at, Some(crop_norm), true);
        // Destination fills the full 324x184 viewport with zero letterbox gaps!
        assert_eq!(fills, at);
        // Top source coordinate skips the 10% browser chrome (>= 108 px).
        assert!(crop_px[1] >= 108.0 && crop_px[3] <= 1080.0);
        // Mapping cropped source origin through DComp transform lands right at (at.x, at.y).
        assert!((origin.0 + crop_px[0] * k - at.x).abs() < 0.5);
        assert!((origin.1 + crop_px[1] * k - at.y).abs() < 0.5);
        let cbox = compute_clip(src, crop_px, fills, k, None, 16.0);
        assert_eq!(cbox.dst, at);
        assert!(cbox.src[1] >= 108.0 && cbox.src[3] > cbox.src[1]);
        assert!(cbox.radii.iter().all(|&r| r > 50.0), "all 4 corners stay cleanly rounded");

        // Out-of-range crop values clamp safely to valid >= 1x1 source pixels.
        let clamped = resolve_src_crop(src, Some(rect(-0.5, 1.2, 2.0, -0.3)));
        assert!(clamped[0] >= 0.0 && clamped[2] <= 1920.0 && clamped[2] > clamped[0]);
        assert!(clamped[1] >= 0.0 && clamped[3] <= 1080.0 && clamped[3] > clamped[1]);

        // Thumb::cropped / map_rect preserve src_crop & cover cleanly.
        let t = Thumb::cropped(42, at, crop_norm, 16.0);
        assert_eq!(t.src_crop, Some(crop_norm));
        assert!(t.cover);
        let mapped = t.map_rect(rect(0.0, 0.0, 486.0, 276.0), None, 24.0);
        assert_eq!(mapped.src_crop, Some(crop_norm));
        assert!(mapped.cover);
    }
}
