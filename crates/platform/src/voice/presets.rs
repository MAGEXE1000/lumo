//! Curated starter voice presets for Lumo's integrated Coda / VoxMix voice mixer.
use super::dsp::{VoiceDspParams, VoiceFxMode};

#[derive(Clone, Debug, PartialEq)]
pub struct BuiltinVoicePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub params: VoiceDspParams,
}

pub fn builtin_presets() -> Vec<BuiltinVoicePreset> {
    vec![
        BuiltinVoicePreset {
            id: "clean-studio",
            name: "Clean Studio",
            subtitle: "Natural vocal polish & noise control",
            params: VoiceDspParams::clean_studio(),
        },
        BuiltinVoicePreset {
            id: "broadcast-warm",
            name: "Broadcast Warm",
            subtitle: "Rich podcast lows & punchy presence",
            params: VoiceDspParams::broadcast_warm(),
        },
        BuiltinVoicePreset {
            id: "gaming-clear",
            name: "Gaming Clear",
            subtitle: "Tight gate & crisp keyboard suppression",
            params: VoiceDspParams::gaming_clear(),
        },
        BuiltinVoicePreset {
            id: "fun-radio",
            name: "Fun Radio",
            subtitle: "Classic walkie-talkie & comms filter",
            params: VoiceDspParams::fun_radio(),
        },
        BuiltinVoicePreset {
            id: "deep-voice",
            name: "Deep Voice",
            subtitle: "Lowered pitch with warm presence",
            params: VoiceDspParams {
                fx_mode: VoiceFxMode::Deep,
                fx_mix: 0.9,
                ..VoiceDspParams::clean_studio()
            },
        },
        BuiltinVoicePreset {
            id: "cave-echo",
            name: "Cave Echo",
            subtitle: "Spacious cavern reverb tail",
            params: VoiceDspParams {
                fx_mode: VoiceFxMode::Cave,
                fx_mix: 0.65,
                ..VoiceDspParams::clean_studio()
            },
        },
    ]
}

pub fn preset_by_id(id: &str) -> Option<VoiceDspParams> {
    builtin_presets()
        .into_iter()
        .find(|p| p.id.eq_ignore_ascii_case(id) || p.name.eq_ignore_ascii_case(id))
        .map(|p| p.params)
}
