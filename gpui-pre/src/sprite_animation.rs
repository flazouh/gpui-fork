//! Motion a monochrome sprite carries with it, which the renderer plays by itself: no view renders, nothing is laid
//! out and no new scene is painted for a step of it. The window presents the scene it has, on every display frame
//! while it is the active window and every [`INACTIVE_SPRITE_INTERVAL`] while it is not.
//!
//! Only the Metal renderer plays it. Ask [`Window::animates_sprites`](crate::Window::animates_sprites), and move the
//! content another way where it says no.

use std::{
    sync::{LazyLock, OnceLock},
    time::{Duration, Instant},
};

/// How often a window that is not active presents a scene with animated sprites.
pub const INACTIVE_SPRITE_INTERVAL: Duration = Duration::from_millis(250);

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
static SWEEP: OnceLock<SweepProfile> = OnceLock::new();

/// The time the renderer plays animated sprites at.
pub fn sprite_clock() -> Duration {
    EPOCH.elapsed()
}

/// How a sweep lights what it crosses. The band is twice as wide as the content and crosses it once a period; a point
/// of the band is a fraction of it, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct SweepProfile {
    /// The share of its own alpha a sprite has outside the band.
    pub floor: f32,
    /// The point of the band where it starts to light.
    pub rise: f32,
    /// The point where it is at full alpha.
    pub peak: f32,
    /// The point where it is back at the floor.
    pub fall: f32,
}

impl Default for SweepProfile {
    fn default() -> Self {
        Self {
            floor: 0.5,
            rise: 0.25,
            peak: 0.5,
            fall: 0.75,
        }
    }
}

/// Sets the profile of every sweep of the app. The first call counts.
pub fn set_sweep_profile(profile: SweepProfile) {
    SWEEP.set(profile).ok();
}

/// The profile in force.
pub fn sweep_profile() -> SweepProfile {
    SWEEP.get().copied().unwrap_or_default()
}

const SPIN: u32 = 1;
const SWEEP_KIND: u32 = 2;
const STEPS: u32 = 1 << 10;
const PERIOD_UNIT_MS: u128 = 10;

/// What a sprite does by itself, as the shader reads it: from the lowest bit, 2 bits of kind, then 10 bits each of
/// where along the content the sprite is, how far into its period the animation is when the clock is at zero, and the
/// period in tens of milliseconds (at most 10.23 s). Zero is a sprite that stands still.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct SpriteAnimation(u32);

impl SpriteAnimation {
    /// The sprite stands still.
    pub const STILL: Self = Self(0);

    /// Turns about its centre, clockwise, once a `period`, `elapsed` into its motion now.
    pub fn spin(period: Duration, elapsed: Duration) -> Self {
        Self::new(SPIN, 0., period, elapsed, sprite_clock())
    }

    /// Is lit by a band of light that crosses the content once a `period`, `elapsed` into its motion now. `at` is
    /// where across the content the sprite is, from 0 to 1. See [`SweepProfile`].
    pub fn sweep(period: Duration, elapsed: Duration, at: f32) -> Self {
        Self::new(SWEEP_KIND, at, period, elapsed, sprite_clock())
    }

    /// Whether the sprite stands still.
    pub fn is_still(self) -> bool {
        self == Self::STILL
    }

    fn new(kind: u32, at: f32, period: Duration, elapsed: Duration, clock: Duration) -> Self {
        let period = (period.as_millis() / PERIOD_UNIT_MS).clamp(1, (STEPS - 1) as u128);
        let period_ms = (period * PERIOD_UNIT_MS) as i128;
        // The renderer knows only its clock: keep how far the motion is ahead of it.
        let ahead = (elapsed.as_millis() as i128 - clock.as_millis() as i128).rem_euclid(period_ms);
        let phase = (ahead * STEPS as i128 / period_ms) as u32;
        let at = (at.clamp(0., 1.) * (STEPS - 1) as f32).round() as u32;
        Self(kind | (at << 2) | (phase << 12) | ((period as u32) << 22))
    }
}
