//! The last pass over the force feedback before the device, for safety: the forces fade in when the wheel is taken
//! (`ffb_fade_in`), and a runaway guard cuts the constant force when it spins the rim away from the centre
//! (`ffb_guard`). Rack feedback always checks for a runaway.

use crate::settings::Settings;
use crate::types::Effects;

/// The forces reach their full strength this long (ms) after the wheel is taken.
pub const FADE_IN_MS: u64 = 1000;
/// The wheel counts as taken again only after this long (ms) without it: one failed read is not a new start.
pub const AWAY_MS: u64 = 500;
/// The guard looks at constant forces of this size and more (device units).
pub const GUARD_FORCE: i32 = 1500;
/// How long (ms) the constant force stays at 0 once the guard trips, and how long it then takes to come back.
pub const CUT_MS: u64 = 2000;
pub const RETURN_MS: u64 = 500;
/// The rim coming back this far (degrees) toward the centre ends a run.
const BACK_DEG: f32 = 8.0;
/// No progress away from the centre for this long (ms) ends a run: the rim is held, or found its balance.
const STILL_MS: u64 = 150;

/// What a run away from the centre must reach to trip the guard: how long, how far, and where it must be by then.
#[derive(Clone, Copy, Debug)]
struct Limits {
    ms: u64,
    travel_deg: f32,
    end_deg: f32,
}

/// The force, as this mod believes the device plays it, pushes outward.
const PUSHED_OUT: Limits = Limits { ms: 400, travel_deg: 90.0, end_deg: 135.0 };
/// As above with the rear sliding: counter-steer torque swings the rim to opposite lock on purpose.
const SLIDING: Limits = Limits { ms: 700, travel_deg: 220.0, end_deg: 300.0 };
/// The force should pull inward yet the rim runs out: a device that plays it the other way round, or a driver turning
/// hard against it. Only a long, fast run counts.
const PULLED_IN: Limits = Limits { ms: 500, travel_deg: 175.0, end_deg: 230.0 };
// A fast movement away from the centre counts in either direction of the constant force.
// This also protects bases which play it with the opposite polarity.
const RACK_ROLLING: Limits = Limits { ms: 96, travel_deg: 38.0, end_deg: 60.0 };
// A driver can cross centre quickly against a correctly restoring force.
// Still cut an abnormal long movement, including a wheel with reversed output.
const RACK_RESISTING: Limits = Limits { ms: 190, travel_deg: 100.0, end_deg: 155.0 };
const RACK_SLIDING: Limits = Limits { ms: 180, travel_deg: 105.0, end_deg: 170.0 };

/// What one tick knows besides the effects.
#[derive(Clone, Copy, Debug, Default)]
pub struct SafetyIn {
    pub now_ms: u64,
    /// At the wheel of a car or a boat, its input read.
    pub helm: bool,
    /// The rim's angle (degrees from the centre, + right), when read.
    pub wheel_deg: Option<f32>,
    /// The constant force is the auto-drive's servo (or its hold), which has a guard of its own.
    pub servo: bool,
    /// The rear tyres are sliding (a drift).
    pub sliding: bool,
    /// The rack model drives the wheel continuously and always uses a runaway guard.
    pub rack: bool,
    /// Short, travel-limited road or collision torque. Runaway detection uses the steady force only.
    pub rack_kick: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafetyEvent {
    FadeIn,
    Runaway,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    since_ms: u64,
    from_deg: f32,
    peak_deg: f32,
    peak_ms: u64,
    /// The sign of the constant force, and the side of the rim (+1 right).
    force: i32,
    side: f32,
}

#[derive(Debug, Default)]
pub struct Safety {
    taken_ms: Option<u64>,
    last_helm_ms: Option<u64>,
    run: Option<Run>,
    cut_ms: Option<u64>,
}

/// +1 when a positive constant force is believed to push the rim right (see [`crate::ffb::device_force`]).
fn device_sign(s: &Settings, rack: bool) -> f32 {
    let reverse = if rack { s.rack_reverse } else { s.impact_strength < 0.0 };
    if reverse ^ s.axis_steer.invert {
        -1.0
    } else {
        1.0
    }
}

fn scaled(v: i32, k: f32) -> i32 {
    ((v as f32 * k / 100.0).round() as i32) * 100
}

impl Safety {
    /// One tick: the effects to send, and what happened (for the log).
    pub fn apply(&mut self, mut e: Effects, i: &SafetyIn, s: &Settings) -> (Effects, Option<SafetyEvent>) {
        let now = i.now_ms;
        let mut event = None;
        // The two periodic effects add up on the device: together within its range, the road texture giving way.
        e.road_magnitude = e.road_magnitude.min(10_000u32.saturating_sub(e.shake_magnitude));
        if i.helm {
            if self.last_helm_ms.is_none_or(|t| now.saturating_sub(t) > AWAY_MS) {
                self.taken_ms = Some(now);
                if s.ffb && s.ffb_fade_in {
                    event = Some(SafetyEvent::FadeIn);
                }
            }
            self.last_helm_ms = Some(now);
        }

        if !s.ffb || !(s.ffb_guard || i.rack) {
            self.run = None;
            self.cut_ms = None;
        } else {
            if self.track(e.constant, i, s) {
                self.cut_ms = Some(now);
                event = Some(SafetyEvent::Runaway);
            }
            if let Some(at) = self.cut_ms {
                let t = now.saturating_sub(at);
                if t >= CUT_MS + RETURN_MS {
                    self.cut_ms = None;
                } else if !i.servo {
                    let k = t.saturating_sub(CUT_MS) as f32 / RETURN_MS as f32;
                    e.constant = scaled(e.constant, k);
                }
            }
        }

        if s.ffb && i.rack && i.helm && !i.servo && i.rack_kick != 0 {
            // A brief road or impact cue can still pass while a runaway has
            // stopped the sustained torque. Leave it headroom inside the stop.
            let room = 10_000 - e.spring_coeff.clamp(0, 10_000);
            let kick = i.rack_kick.clamp(-room, room);
            let steady = room - kick.abs();
            e.constant = e.constant.clamp(-steady, steady) + kick;
        }

        if s.ffb_fade_in && i.helm {
            if let Some(t) = self.taken_ms.map(|t| now.saturating_sub(t)).filter(|&t| t < FADE_IN_MS) {
                // The damper stays whole: it only ever resists the rim.
                let k = t as f32 / FADE_IN_MS as f32;
                e.spring_coeff = scaled(e.spring_coeff, k);
                e.constant = scaled(e.constant, k);
                e.shake_magnitude = scaled(e.shake_magnitude as i32, k) as u32;
                // In units, not steps of 100: the texture is often under 1%.
                e.road_magnitude = (e.road_magnitude as f32 * k).round() as u32;
            }
        }
        (e, event)
    }

    /// Follows the rim under the constant force `force`; true when a run away from the centre trips the guard.
    fn track(&mut self, force: i32, i: &SafetyIn, s: &Settings) -> bool {
        let threshold = if i.rack { 750 } else { GUARD_FORCE };
        let deg = match i.wheel_deg.filter(|d| d.is_finite()) {
            Some(d) if i.helm && !i.servo && self.cut_ms.is_none() && force.abs() >= threshold => d,
            _ => {
                self.run = None;
                return false;
            }
        };
        let now = i.now_ms;
        let side = if deg < 0.0 { -1.0 } else { 1.0 };
        let out = deg.abs();
        let start = Run { since_ms: now, from_deg: out, peak_deg: out, peak_ms: now, force: force.signum(), side };
        let Some(run) = self.run.as_mut() else {
            self.run = Some(start);
            return false;
        };
        if run.force != force.signum()
            || run.side != side
            || out < run.peak_deg - BACK_DEG
            || now.saturating_sub(run.peak_ms) > STILL_MS
        {
            *run = start;
            return false;
        }
        if out > run.peak_deg + 0.5 {
            run.peak_deg = out;
            run.peak_ms = now;
        }
        let pushed_out = run.force as f32 * device_sign(s, i.rack) == side;
        let lim = match (i.rack, i.sliding, pushed_out) {
            (true, true, _) => RACK_SLIDING,
            (true, false, true) => RACK_ROLLING,
            (true, false, false) => RACK_RESISTING,
            (false, true, _) => SLIDING,
            (false, false, true) => PUSHED_OUT,
            (false, false, false) => PULLED_IN,
        };
        let elapsed = now.saturating_sub(run.since_ms);
        let travel = run.peak_deg - run.from_deg;
        let fast_enough = !i.rack || travel >= elapsed as f32 * lim.travel_deg / (lim.ms * 2) as f32;
        if !fast_enough && elapsed >= lim.ms * 2 {
            *run = start;
        }
        fast_enough && elapsed >= lim.ms && travel >= lim.travel_deg && out >= lim.end_deg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s() -> Settings {
        Settings { ffb: true, ..Settings::default() }
    }
    fn at(now_ms: u64) -> SafetyIn {
        SafetyIn { now_ms, helm: true, ..SafetyIn::default() }
    }
    fn full() -> Effects {
        Effects { spring_coeff: 4000, spring_sat: 10_000, damper_coeff: 1500, shake_magnitude: 2000, shake_period_us: 25_000, road_magnitude: 400, road_period_us: 66_667, constant: 6000, ..Effects::default() }
    }

    #[test]
    fn the_rack_guard_detects_fast_outward_motion_with_either_motor_polarity() {
        let settings = Settings { ffb: true, ffb_guard: false, ffb_fade_in: false, ..Settings::default() };
        for sign in [-1, 1] {
            let effects = Effects { constant: sign * 1600, ..Effects::default() };
            let mut safety = Safety::default();
            let mut cut = None;
            for t in (0..=340).step_by(4) {
                let input = SafetyIn { wheel_deg: Some(20.0 + t as f32 * 0.5), rack: true, ..at(t) };
                let (out, event) = safety.apply(effects, &input, &settings);
                if event == Some(SafetyEvent::Runaway) {
                    assert_eq!(out.constant, 0);
                    cut = input.wheel_deg;
                    break;
                }
            }
            if sign > 0 {
                assert!(cut.is_some_and(|angle| angle < 85.0));
            } else {
                assert!(cut.is_some_and(|angle| (155.0..175.0).contains(&angle)));
            }
            let mut safety = Safety::default();
            for t in (0..=1200).step_by(4) {
                let input = SafetyIn { wheel_deg: Some(20.0 + t as f32 * 0.13), rack: true, ..at(t) };
                assert_eq!(safety.apply(effects, &input, &settings), (effects, None));
            }
        }
    }

    #[test]
    fn a_road_kick_is_felt_while_the_guard_mutes_the_rack() {
        let settings = Settings { ffb: true, ffb_guard: false, ffb_fade_in: false, ..Settings::default() };
        let mut safety = Safety { cut_ms: Some(100), ..Safety::default() };
        let base = Effects { constant: 2000, spring_coeff: 2500, ..Default::default() };
        let input = SafetyIn { rack: true, rack_kick: -2800, wheel_deg: Some(120.0), ..at(350) };
        assert_eq!(safety.apply(base, &input, &settings).0.constant, -2800);
        let again = SafetyIn { now_ms: 420, rack_kick: 0, ..input };
        assert_eq!(safety.apply(base, &again, &settings).0.constant, 0);
    }

    #[test]
    fn the_road_channel_fades_in_and_fits_with_the_shake() {
        let mut f = Safety::default();
        assert_eq!(f.apply(full(), &at(5000), &s()).0.road_magnitude, 0);
        for t in (5004..5500).step_by(4) {
            f.apply(full(), &at(t), &s());
        }
        assert_eq!(f.apply(full(), &at(5500), &s()).0.road_magnitude, 200);
        let off = Settings { ffb_fade_in: false, ffb_guard: false, ..s() };
        assert_eq!(f.apply(full(), &at(5504), &off).0, full());
        for (shake, want) in [(9700, 300), (10_000, 0), (12_000, 0)] {
            let e = Effects { shake_magnitude: shake, ..full() };
            assert_eq!(f.apply(e, &at(5508), &off).0.road_magnitude, want, "{shake}");
        }
    }

    #[test]
    fn the_forces_fade_in_over_a_second_and_the_damper_does_not() {
        let mut f = Safety::default();
        let (e, ev) = f.apply(full(), &at(5000), &s());
        assert_eq!((e.spring_coeff, e.constant, e.shake_magnitude, e.damper_coeff), (0, 0, 0, 1500));
        assert_eq!(ev, Some(SafetyEvent::FadeIn));
        for t in (5004..5500).step_by(4) {
            f.apply(full(), &at(t), &s());
        }
        let (e, ev) = f.apply(full(), &at(5500), &s());
        assert_eq!((e.spring_coeff, e.constant, e.shake_magnitude), (2000, 3000, 1000));
        assert_eq!(ev, None);
        for t in (5504..6000).step_by(4) {
            f.apply(full(), &at(t), &s());
        }
        assert_eq!(f.apply(full(), &at(6000), &s()).0, full());
    }

    #[test]
    fn a_failed_read_does_not_fade_again_but_a_new_seating_does() {
        let mut f = Safety::default();
        for t in (0..=2000).step_by(4) {
            f.apply(full(), &at(t), &s());
        }
        f.apply(full(), &SafetyIn { now_ms: 2004, ..SafetyIn::default() }, &s());
        assert_eq!(f.apply(full(), &at(2300), &s()), (full(), None));
        assert_eq!(f.apply(full(), &at(4000), &s()).1, Some(SafetyEvent::FadeIn));
    }

    #[test]
    fn a_passenger_is_not_faded() {
        let riding = SafetyIn { now_ms: 10, ..SafetyIn::default() };
        assert_eq!(Safety::default().apply(full(), &riding, &s()), (full(), None));
    }

    #[test]
    fn both_off_change_nothing() {
        let off = Settings { ffb_fade_in: false, ffb_guard: false, ..s() };
        let mut f = Safety::default();
        for k in 0..500u64 {
            let i = SafetyIn { wheel_deg: Some(k as f32), ..at(4 * k) };
            assert_eq!(f.apply(full(), &i, &off), (full(), None));
        }
    }

    /// The rim from `from` degrees at `deg_s` for `ms`, under `force`, after the fade: whether the guard tripped.
    fn spin(force: i32, from: f32, deg_s: f32, ms: u64, tweak: impl Fn(&mut SafetyIn)) -> bool {
        let mut f = Safety::default();
        for t in (0..2000).step_by(4) {
            f.apply(Effects::default(), &at(t), &s());
        }
        let mut tripped = false;
        for t in (0..ms).step_by(4) {
            let mut i = SafetyIn { wheel_deg: Some(from + deg_s * t as f32 / 1000.0), ..at(2000 + t) };
            tweak(&mut i);
            let (_, ev) = f.apply(Effects { constant: force, ..Effects::default() }, &i, &s());
            tripped |= ev == Some(SafetyEvent::Runaway);
        }
        tripped
    }

    #[test]
    fn a_rim_spun_outward_by_the_force_is_caught() {
        assert!(spin(4000, 40.0, 350.0, 700, |_| {}));
        assert!(spin(-4000, -40.0, -350.0, 700, |_| {}), "to the left too");
    }

    #[test]
    fn a_short_kick_a_weak_force_and_a_held_rim_are_not() {
        assert!(!spin(4000, 40.0, 350.0, 250, |_| {}), "a kick");
        assert!(!spin(1000, 40.0, 350.0, 900, |_| {}), "weak");
        assert!(!spin(4000, 200.0, 0.0, 3000, |_| {}), "held");
        assert!(!spin(4000, 300.0, -300.0, 900, |_| {}), "coming back to the centre");
    }

    #[test]
    fn drift_counter_steer_is_left_alone() {
        assert!(!spin(4000, 10.0, 450.0, 560, |i| i.sliding = true));
        assert!(spin(4000, 10.0, 450.0, 1200, |i| i.sliding = true), "but a rim that keeps going is not a drift");
    }

    #[test]
    fn turning_into_a_corner_against_the_force_needs_a_long_run() {
        assert!(!spin(-3000, 20.0, 300.0, 520, |_| {}));
        assert!(spin(-3000, 20.0, 500.0, 900, |_| {}), "a device that plays it the other way round");
    }

    #[test]
    fn the_auto_drive_servo_is_not_watched() {
        assert!(!spin(4000, 40.0, 350.0, 1500, |i| i.servo = true));
    }

    #[test]
    fn the_cut_holds_two_seconds_then_comes_back() {
        let mut f = Safety::default();
        for t in (0..2000).step_by(4) {
            f.apply(Effects::default(), &at(t), &s());
        }
        let push = Effects { constant: 4000, ..Effects::default() };
        let mut t = 2000;
        loop {
            let i = SafetyIn { wheel_deg: Some(40.0 + 0.35 * (t - 2000) as f32), ..at(t) };
            let (e, ev) = f.apply(push, &i, &s());
            if ev == Some(SafetyEvent::Runaway) {
                assert_eq!(e.constant, 0);
                break;
            }
            t += 4;
            assert!(t < 4000);
        }
        let mut force_until = |from: u64, to: u64| {
            let mut out = 0;
            for now in (from..=to).step_by(100) {
                out = f.apply(push, &SafetyIn { wheel_deg: Some(0.0), ..at(now) }, &s()).0.constant;
            }
            out
        };
        assert_eq!(force_until(t, t + 1900), 0);
        assert_eq!(force_until(t + 2000, t + 3000), 4000);
    }
}
