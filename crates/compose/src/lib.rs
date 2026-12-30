//! The drawing side of the shell. Containers live in the system compositor, which animates
//! them on its own; what is inside them is painted with Direct2D only when it changes.
pub mod effect;
pub mod gfx;
pub mod glass;
pub mod icons;
pub mod painter;
pub mod parts;
pub mod play;
pub mod thumbs;

pub use gfx::{Gfx, Layer};
pub use glass::{Backdrop, Glass, GlassStyle, Shape};
pub use icons::{draw_mail_hero_stack, draw_provider_badge, MailBrand};
pub use painter::{Align, Bitmap, Painter, TextStyle};
pub use parts::{enter_visual, Entrance, MoonFill, RingGauge, SliderBar, WavyBar};
pub use play::{ClipDrop, ClipDropKind, DustVanish, WindowMorph};
pub use smooth_shapes::color::dominant_color_bgra;
pub use thumbs::{Thumb, Thumbs};
