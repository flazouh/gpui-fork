//! Motion a monochrome sprite carries with it, which the renderer plays by itself: no view renders, nothing is laid
//! out and no new scene is painted for a step of it. The window presents the scene it has: while it is the active
//! window, on every display tick; while it is not, every [`INACTIVE_SPRITE_INTERVAL`]. A scene that holds only a blink is
//! presented at the blink's toggles instead ([`SceneAnimation`]): it is the same pixels between them.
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
static SLIDE: OnceLock<SlideProfile> = OnceLock::new();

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

/// How a slide eases: a CSS `cubic-bezier(x1, y1, x2, y2)` from the start of the move to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct SlideProfile {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

impl Default for SlideProfile {
    /// `cubic-bezier(.16, 1, .3, 1)`, an ease out.
    fn default() -> Self {
        Self {
            x1: 0.16,
            y1: 1.,
            x2: 0.3,
            y2: 1.,
        }
    }
}

/// Sets the easing of every slide of the app. The first call counts.
pub fn set_slide_profile(profile: SlideProfile) {
    SLIDE.set(profile).ok();
}

/// The easing in force.
pub fn slide_profile() -> SlideProfile {
    SLIDE.get().copied().unwrap_or_default()
}

const SPIN: u32 = 1;
const SWEEP_KIND: u32 = 2;
const SLIDE_KIND: u32 = 3;
const STEPS: u32 = 1 << 10;
const PERIOD_UNIT_MS: u128 = 10;
const BLINK_BIT: u32 = 1 << 2;
const SLIDE_REACH: u32 = (1 << 8) - 1;
const SLIDE_WRAP_MS: u128 = STEPS as u128 * PERIOD_UNIT_MS;

/// What the sprites of a scene ask of the window that presents it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum SceneAnimation {
    /// Nothing moves: the scene is presented when it changes.
    #[default]
    Still,
    /// Only a blink, which changes at its toggles and between them is the same pixels: the window presents the scene
    /// again at each toggle ([`SpriteAnimation::next_toggle`]) and at no other time.
    Stepped(SpriteAnimation),
    /// Something moves at every display tick: the window presents the scene on each.
    Continuous,
}

impl SceneAnimation {
    /// What a scene asks that holds what `self` and `other` ask. Two blinks that differ are two clocks: that is a
    /// tick at a time, as a continuous one.
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Still, x) | (x, Self::Still) => x,
            (Self::Stepped(a), Self::Stepped(b)) if a == b => Self::Stepped(a),
            _ => Self::Continuous,
        }
    }
}

/// What a sprite does by itself, as the shader reads it: from the lowest bit, 2 bits of kind, then 10 bits each of
/// where along the content the sprite is, how far into its period the animation is when the clock is at zero, and the
/// period in tens of milliseconds (at most 10.23 s). Zero is a sprite that stands still.
///
/// Kind 3 has two forms, told by the bit after the kind. A blink (bit set) reads the period and phase as a spin does,
/// and fills its bounds with its colour (the renderer samples the middle of its tile): see
/// [`Window::paint_solid_sprite`](crate::Window::paint_solid_sprite).
/// A slide reads: 8 bits of distance in device pixels and a bit for whether it arrives, then the start of the move in tens
/// of milliseconds on the clock modulo 10.24 s, and the duration in tens of milliseconds.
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

    /// Shows for the first half of each `period` and hides for the second, `elapsed` into its period now: the blink of a
    /// caret. The renderer plays it with no frame asked.
    pub fn blink(period: Duration, elapsed: Duration) -> Self {
        Self::blink_at(period, elapsed, sprite_clock())
    }

    fn blink_at(period: Duration, elapsed: Duration, clock: Duration) -> Self {
        Self(Self::new(SLIDE_KIND, 0., period, elapsed, clock).0 | BLINK_BIT)
    }

    /// Leaves its place: moves up by `distance` device pixels once, on the easing of [`SlideProfile`] over `duration`
    /// (at most 10.23 s), `elapsed` into its motion now, and stays there. Paint the content where it rests: a glyph or
    /// SVG painted outside its clip is dropped, so the renderer cannot move it in. Draw the content again before 10.24 s
    /// after the start, or the move plays again. The clip of the sprite does not move.
    pub fn slide_out(distance: f32, duration: Duration, elapsed: Duration) -> Self {
        Self::slide_at(distance, false, duration, elapsed, sprite_clock())
    }

    /// Arrives at its place: starts `distance` device pixels below it and moves up to it once, as [`Self::slide_out`]
    /// leaves.
    pub fn slide_in(distance: f32, duration: Duration, elapsed: Duration) -> Self {
        Self::slide_at(distance, true, duration, elapsed, sprite_clock())
    }

    fn slide_at(distance: f32, arrives: bool, duration: Duration, elapsed: Duration, clock: Duration) -> Self {
        let duration = (duration.as_millis() / PERIOD_UNIT_MS).clamp(1, (STEPS - 1) as u128);
        let started = (clock.as_millis() as i128 - elapsed.as_millis() as i128).rem_euclid(SLIDE_WRAP_MS as i128);
        let start = (started / PERIOD_UNIT_MS as i128) as u32;
        let distance = distance.clamp(0., SLIDE_REACH as f32).round() as u32;
        Self(SLIDE_KIND | (distance << 3) | ((arrives as u32) << 11) | (start << 12) | ((duration as u32) << 22))
    }

    /// Whether the sprite stands still.
    pub fn is_still(self) -> bool {
        self == Self::STILL
    }

    /// What a window that presents a scene holding this sprite owes it.
    pub fn scene_animation(self) -> SceneAnimation {
        if self.is_still() {
            SceneAnimation::Still
        } else if self.is_blink() {
            SceneAnimation::Stepped(self)
        } else {
            SceneAnimation::Continuous
        }
    }

    fn is_blink(self) -> bool {
        self.0 & 3 == SLIDE_KIND && self.0 & BLINK_BIT != 0
    }

    /// For a blink: the time from `clock` to the next moment it shows or hides, a millisecond past it so a scene
    /// presented then shows the new state. `None` for any other sprite.
    pub fn next_toggle(self, clock: Duration) -> Option<Duration> {
        if !self.is_blink() {
            return None;
        }
        let period_ms = u64::from((self.0 >> 22) & 1023) * 10;
        let phase = f64::from((self.0 >> 12) & 1023) / 1024.;
        let into = (clock.as_millis() as u64 % period_ms) as f64 / period_ms as f64;
        let progress = (into + phase).fract();
        let left = if progress < 0.5 { 0.5 - progress } else { 1. - progress };
        Some(Duration::from_secs_f64(left * period_ms as f64 / 1000.) + Duration::from_millis(1))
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

    /// The shader's arithmetic for a slide: how far it has come, from 0 to 1, its distance in pixels and whether it arrives.
    fn slide_progress(word: u32, clock_ms: u64) -> (f64, u32, bool) {
        let distance = (word >> 3) & 255;
        let arrives = (word >> 11) & 1 == 1;
        let start = u64::from((word >> 12) & 1023) * 10;
        let duration = u64::from((word >> 22) & 1023) * 10;
        let since = (clock_ms % 10240 + 10240 - start) % 10240;
        (if since < duration { since as f64 / duration as f64 } else { 1. }, distance, arrives)
    }

    #[test]
    fn a_slide_starts_when_asked_runs_its_duration_and_stays_at_its_end() {
        for arrives in [false, true] {
            for clock in [0u64, 7, 10_235, 86_400_000, 4_000_000_000] {
                for elapsed in [0u64, 100, 499] {
                    let word = SpriteAnimation::slide_at(17.6, arrives, Duration::from_millis(500), Duration::from_millis(elapsed), Duration::from_millis(clock));
                    let (at, distance, flag) = slide_progress(word.0, clock);
                    assert_eq!((distance, flag), (18, arrives));
                    assert!((at - elapsed as f64 / 500.).abs() < 0.02, "at its start, clock {clock} elapsed {elapsed}");
                    assert_eq!(slide_progress(word.0, clock + 500 - elapsed).0, 1., "done after its duration");
                    assert_eq!(slide_progress(word.0, clock + 9_000).0, 1., "and still done 9 s on");
                }
            }
        }
    }

    #[test]
    fn a_blink_shows_for_half_its_period_from_when_it_is_asked_for_and_is_not_a_slide() {
        for clock in [0u64, 333, 10_235, 86_400_000, 4_000_000_000] {
            for elapsed in [0u64, 250, 780] {
                let word = SpriteAnimation::blink_at(Duration::from_millis(1000), Duration::from_millis(elapsed), Duration::from_millis(clock)).0;
                assert_eq!(word & 3, 3);
                assert_eq!((word >> 2) & 1, 1, "told from a slide");
                for ahead in [30u64, 170, 330, 610, 770, 970] {
                    let shown = progress(word, clock + ahead) < 0.5;
                    assert_eq!(shown, (elapsed + ahead) % 1000 < 500, "clock {clock} elapsed {elapsed} ahead {ahead}");
                }
            }
        }
    }

    #[test]
    fn a_slide_is_not_a_still_sprite() {
        assert!(!SpriteAnimation::slide_out(10., Duration::from_millis(500), Duration::ZERO).is_still());
        assert!(!SpriteAnimation::slide_in(10., Duration::from_millis(500), Duration::ZERO).is_still());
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

    #[test]
    fn a_blink_asks_for_a_present_at_each_toggle_and_a_spin_for_every_tick() {
        let blink = SpriteAnimation::blink_at(Duration::from_millis(1000), Duration::ZERO, Duration::from_millis(0));
        assert_eq!(blink.scene_animation(), SceneAnimation::Stepped(blink));
        let ms = |n| Duration::from_millis(n);
        // Shown for the first half: the next change is the hide at 500 ms.
        assert_eq!(blink.next_toggle(ms(0)), Some(ms(501)));
        assert_eq!(blink.next_toggle(ms(200)), Some(ms(301)));
        // Hidden for the second half: the next change is the show at 1000 ms.
        assert_eq!(blink.next_toggle(ms(500)), Some(ms(501)));
        assert_eq!(blink.next_toggle(ms(900)), Some(ms(101)));
        assert_eq!(blink.next_toggle(ms(1000)), Some(ms(501)));
        // A blink that began 300 ms before the clock's zero is 300 ms into its period there.
        let early = SpriteAnimation::blink_at(Duration::from_millis(1000), ms(300), ms(0));
        let left = early.next_toggle(ms(0)).unwrap().as_secs_f64() * 1000.;
        assert!((left - 201.).abs() < 1.5, "the phase has 1/1024 of a period to count in: {left}");
        let spin = SpriteAnimation::spin(Duration::from_secs(1), Duration::ZERO);
        assert_eq!(spin.scene_animation(), SceneAnimation::Continuous);
        assert_eq!(spin.next_toggle(ms(0)), None);
        assert_eq!(SpriteAnimation::STILL.scene_animation(), SceneAnimation::Still);
    }

    #[test]
    fn two_blinks_that_differ_are_asked_for_at_every_tick() {
        let a = SpriteAnimation::blink_at(Duration::from_millis(1000), Duration::ZERO, Duration::ZERO).scene_animation();
        let b = SpriteAnimation::blink_at(Duration::from_millis(1000), Duration::from_millis(250), Duration::ZERO).scene_animation();
        assert_eq!(a.merge(a), a);
        assert_eq!(SceneAnimation::Still.merge(a), a);
        assert_eq!(a.merge(b), SceneAnimation::Continuous);
        assert_eq!(a.merge(SceneAnimation::Continuous), SceneAnimation::Continuous);
    }
}
