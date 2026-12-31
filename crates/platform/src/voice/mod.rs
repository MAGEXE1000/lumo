//! Integrated Coda / VoxMix native Rust voice DSP, multi-bus (`A1`/`A2`/`B1`/`B2`) WASAPI
//! virtual/hardware routing, and single-app WASAPI process-loopback engine.
//!
//! Strictly lazy-allocated: zero audio threads and zero DSP memory until `VoiceEngine::start` is called.
pub mod dsp;
pub mod engine;
pub mod presets;

pub use dsp::{db_to_lin, lin_to_db, snap_midi_to_scale, DspMeterSnapshot, VoiceDspChain, VoiceDspParams, VoiceFxMode};
pub use engine::{
    default_capture_device, default_hardware_output, enumerate_devices, enumerate_routable_apps,
    is_virtual_audio_device, open_virtual_cable_setup, preferred_virtual_output, AudioDevice,
    PttGate, RoutableApp, VoiceEngine, VoiceLiveControls, VoiceMeters, VoiceRouteConfig,
};
pub use presets::{builtin_presets, preset_by_id, BuiltinVoicePreset};
