//! Native uFor mathematics, independent of Python and host applications.

#![forbid(unsafe_code)]
#![doc = include_str!("../../../doc/rust.md")]

pub mod accidentals;
pub mod arpeggiator;
pub mod arpeggiator_capture;
pub mod arrangement;
pub mod assets;
pub mod audio_features;
pub mod automation;
pub mod binding;
pub mod broadcast;
pub mod codec;
pub mod control;
pub mod effects;
pub mod envelfo;
pub mod envelope;
pub mod error;
pub mod events;
pub mod expression;
pub mod fixture;
pub mod fm;
mod graph;
pub mod identifier;
mod identifier_ranges;
pub mod instrument_trace;
pub mod interface;
pub mod library;
pub mod light_animation;
pub mod light_effects;
pub mod light_math;
pub mod lights;
pub mod modulation;
pub mod musical;
pub mod number;
pub mod oscillator;
pub mod performance_binding;
pub mod playback;
pub mod preset;
pub mod quantity;
pub mod recording;
pub mod samples;
pub mod scala;
pub mod scale;
pub mod score;
pub mod selector;
pub mod sequence;
pub mod slideshow;
pub mod synth;
pub mod synth_pitch;
pub mod time;
pub mod tuning;
pub mod units;
pub mod voice_admission;
pub mod voice_release;
pub mod voice_start;
pub mod yamaha;
