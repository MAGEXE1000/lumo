//! The drawing side of the shell. Containers live in the system compositor, which animates
//! them on its own; what is inside them is painted with Direct2D only when it changes.
pub mod brands;
pub mod effect;
pub mod gfx;
pub mod glass;
pub mod icons;
pub mod live_wall;
pub mod painter;
pub mod parts;
pub mod play;
pub mod thumbs;
pub mod waves;

pub use brands::{brand_color, draw_ai_thinking_dots, draw_ai_working_ring, draw_brand, Brand};
pub use gfx::{Gfx, Layer};
pub use glass::{Backdrop, Glass, GlassStyle, Shape};
pub use icons::{draw_mail_hero_stack, draw_provider_badge, MailBrand};
pub use live_wall::{
    draw_wall_preview, physical_viewport_for, render_wall_rgba, render_wall_rgba_at_time, swapchain_size_for,
    worker_local_rect, LiveWallpaper, WallScene,
};
pub use painter::{Align, Bitmap, Painter, TextStyle};
pub use parts::{
    draw_soft_pulse_ring, draw_storage_dot_matrix, enter_visual, AiOrbitRing, AiThinkingDots, DropShockwave, Entrance,
    MatrixSegment, MoonFill, RingGauge, SliderBar, SoftPulse, TabPill, WavyBar,
};
pub use play::{group_morph_in, group_morph_out, ClipDrop, ClipDropKind, DustVanish, WindowMorph};
pub use lumo_shapes::color::dominant_color_bgra;
pub use thumbs::{Thumb, Thumbs};
