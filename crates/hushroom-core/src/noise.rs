//! Noise suppression for Discord voice's microphone, and the voice gate's
//! sensitivity. DeepFilterNet 3 takes out noise by default, keyboard clicks
//! included; RNNoise stays available to compare. Both work on 10 ms blocks at
//! 48 kHz, as the microphone does.
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

/// Which network takes out the microphone's noise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Suppressor {
    #[default]
    DeepFilterNet,
    RNNoise,
    /// Leaves the noise in; RNNoise still tells the gate which blocks are
    /// speech.
    Off,
}

/// How far the suppressor turns noise down. Less leaves some of the room in,
/// which can sound more natural. Below 20 dB, DeepFilterNet's leftover typing
/// got past the voice gate's level: at 12 dB the gate sent 81-86% of pauses
/// with typing, rather than 6.4% at full strength.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strength {
    /// Takes out all the noise it can, and with it high-pitched giggles and
    /// breathy laughs, which DeepFilterNet takes for noise.
    Full,
    /// Sends about half of such a laugh, and as little typing in pauses as
    /// Full does.
    #[default]
    Medium,
    Light,
}

impl Strength {
    /// The attenuation limit, in dB.
    const fn limit(self) -> f32 {
        match self {
            Strength::Full => FULL,
            Strength::Medium => 30.0,
            Strength::Light => 20.0,
        }
    }
}

/// An attenuation limit of this many dB or more takes out all the noise the
/// network can.
const FULL: f32 = 100.0;

/// The quietest speech the voice gate sends unless changed, in RMS dBFS after
/// processing.
pub const DEFAULT_SENSITIVITY: f32 = -60.0;

static SUPPRESSOR: AtomicU8 = AtomicU8::new(0);
static LIMIT: AtomicU32 = AtomicU32::new(Strength::Medium.limit().to_bits());
static SENSITIVITY: AtomicU32 = AtomicU32::new(DEFAULT_SENSITIVITY.to_bits());
static DEREVERB: AtomicBool = AtomicBool::new(false);
static DECLICK: AtomicBool = AtomicBool::new(true);

/// Chooses the suppressor for every call; a call going on switches at its
/// next block.
pub fn set(suppressor: Suppressor) {
    SUPPRESSOR.store(suppressor as u8, Ordering::Relaxed);
}

pub fn chosen() -> Suppressor {
    match SUPPRESSOR.load(Ordering::Relaxed) {
        1 => Suppressor::RNNoise,
        2 => Suppressor::Off,
        _ => Suppressor::DeepFilterNet,
    }
}

/// Sets how far every call's suppressor turns noise down; a call going on
/// takes it at its next block.
pub fn set_strength(strength: Strength) {
    set_limit(strength.limit());
}

/// Limits how far the suppressor turns noise down, in dB, by mixing some of
/// the microphone back in.
pub(crate) fn set_limit(decibels: f32) {
    LIMIT.store(decibels.to_bits(), Ordering::Relaxed);
}

/// Sets the quietest speech the voice gate sends in every call, in RMS dBFS
/// after processing; a call going on takes it at its next block.
pub fn set_sensitivity(decibels: f32) {
    SENSITIVITY.store(decibels.to_bits(), Ordering::Relaxed);
}

/// Takes a room's late reverb out of every call's microphone, before the
/// noise; a call going on takes it at its next block.
pub fn set_dereverb(on: bool) {
    DEREVERB.store(on, Ordering::Relaxed);
}

/// Takes what DeepFilterNet leaves of clicks out of every call's microphone,
/// as [`crate::declick`] does; on unless this says otherwise. A call going on
/// takes it at its next block.
pub fn set_declick(on: bool) {
    DECLICK.store(on, Ordering::Relaxed);
}

