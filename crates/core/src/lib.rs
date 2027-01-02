//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod agents;
pub mod annotate;
pub mod bubble;
pub mod bundle;
pub mod calc;
pub mod codes;
pub mod config;
pub mod convert;
pub mod date;
pub mod edit;
pub mod feeds;
pub mod i18n;
pub mod ics;
pub mod layout;
pub mod live;
pub mod looks;
pub mod qr;
pub mod quickadd;
pub mod release;
pub mod removal;
pub mod search;
pub mod stash;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod tray_menu;
pub mod usage;

pub use lumo_shapes::{color, geom, rect, Rect};

/// The one place the product name lives.
pub const APP: &str = "Lumo";
