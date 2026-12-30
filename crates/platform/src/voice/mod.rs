//! Integrated Coda / VoxMix native Rust voice DSP, virtual output, sidetone monitor, and
//! single-app WASAPI process-loopback routing engine.
//!
//! Strictly lazy-allocated: zero audio threads and zero DSP memory until `VoiceEngine::start` is called.
pub mod dsp;
pub mod engine;
pub mod presets;

pub use dsp::{db_to_lin, lin_to_db, DspMeterSnapshot, VoiceDspChain, VoiceDspParams, VoiceFxMode};
pub use engine::{
    enumerate_devices, enumerate_routable_apps, is_virtual_audio_device, open_virtual_cable_setup,
    AudioDevice, RoutableApp, VoiceEngine, VoiceMeters, VoiceRouteConfig,
};
pub use presets::{builtin_presets, preset_by_id, BuiltinVoicePreset};
