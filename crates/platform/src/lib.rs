//! Everything the shell asks of Windows, one module per feature.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
pub mod agents;
pub mod ai_accounts;
pub mod airdrop;
pub mod apps;
pub mod audio;
pub mod bt_battery;
pub mod caffeine;
pub mod capture;
pub mod clipboard;
pub mod cursors;
pub mod desktop;
pub mod disk;
pub mod downloads;
pub mod drag;
pub mod files;
pub mod image;
pub mod keys;
pub mod lyrics;
pub mod mail;
pub mod media;
pub mod net;
pub mod notify;
pub mod power;
pub mod privacy;
pub mod recorder;
pub mod shelf_ops;
pub mod sqlite;
pub mod startup;
pub mod stats;
pub mod taskmgr;
pub mod taskbar;
pub mod tray;
pub mod uninstall;
pub mod usb;
pub mod util;
pub mod vault;
pub mod voice;
pub mod wallpaper;
pub mod weather;
pub mod web;
pub mod wins;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

pub use windows::core::{Error, Result};
