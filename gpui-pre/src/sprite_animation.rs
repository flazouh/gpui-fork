//! Motion a monochrome sprite carries with it, which the renderer plays by itself: no view renders, nothing is laid
//! out and no new scene is painted for a step of it. The window presents the scene it has: while it is the active
//! window, every [`ACTIVE_SPRITE_INTERVAL`], or every display tick while the scene holds an animation that asks for the
//! display's rate; while it is not, every [`INACTIVE_SPRITE_INTERVAL`].
//!
//! Only the Metal renderer plays it. Ask [`Window::animates_sprites`](crate::Window::animates_sprites), and move the
//! content another way where it says no.

use std::{
    sync::{LazyLock, OnceLock},
    time::{Duration, Instant},
};

/// How often the active window presents a scene with animated sprites: 30 times a second on a display of 60 or 120 Hz.
/// Each present costs about the same CPU whatever the display, and a spinner or a shimmer looks no smoother above it.
pub const ACTIVE_SPRITE_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 30);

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
/// A sweep the window presents on every display tick. The shader reads any kind but [`SPIN`] as a sweep.
const SWEEP_AT_DISPLAY_RATE: u32 = 3;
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

    /// A [`SpriteAnimation::sweep`] that moves at the display's rate: the whole window presents on every display tick
    /// while it is the active one and holds such a sprite, so keep it for what the reader is watching.
    pub fn sweep_at_display_rate(period: Duration, elapsed: Duration, at: f32) -> Self {
        Self::new(SWEEP_AT_DISPLAY_RATE, at, period, elapsed, sprite_clock())
    }

    /// Whether the sprite asks for the display's rate.
    pub fn is_at_display_rate(self) -> bool {
        self.0 & 3 == SWEEP_AT_DISPLAY_RATE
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader's arithmetic on the packed word, as a fraction of the period.
    fn progress(word: u32, clock_ms: u64) -> f64 {
        let period = u64::from((word >> 22) & 1023) * 10;
        let phase = f64::from((word >> 12) & 1023) / 1024.;
        ((clock_ms % period) as f64 / period as f64 + phase).fract()
    }

    #[test]
    fn the_shader_reads_the_time_the_motion_is_at() {
        for period in [1000, 2500] {
            for elapsed in [0, 999, 12_345, 987_654_321] {
                for clock in [0, 7, 86_400_000] {
                    let animation = SpriteAnimation::new(
                        SWEEP_KIND,
                        0.5,
                        Duration::from_millis(period),
                        Duration::from_millis(elapsed),
                        Duration::from_millis(clock),
                    );
                    for later in [0, 333, 10_000] {
                        let want = ((elapsed + later) % period) as f64 / period as f64;
                        let off = (progress(animation.0, clock + later) - want).abs();
                        // Ten bits of phase: within a thousandth of the period.
                        assert!(off.min(1. - off) < 1. / 1000.);
                    }
                }
            }
        }
    }
}
