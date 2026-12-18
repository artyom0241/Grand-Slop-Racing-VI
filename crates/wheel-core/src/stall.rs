//! Clutch starts and engine stalls in the sequential and H-pattern modes.
//! This state machine uses the pedals, selected gear and the car's speed.

/// Under this speed (km/h) an engaged clutch can stall the engine, by gear (reverse as 1st).
pub fn stall_below_kmh(gear: i32) -> f32 {
    match gear.abs() {
        0 => 0.0,
        1 => 3.0,
        2 => 7.0,
        3 => 12.0,
        4 => 18.0,
        5 => 25.0,
        _ => 30.0,
    }
}

/// The throttle that keeps the engine alive under that speed, by gear; None: no throttle does.
pub fn gas_to_pull_away(gear: i32) -> Option<f32> {
    match gear.abs() {
        1 => Some(0.12),
        2 => Some(0.35),
        3 => Some(0.65),
        _ => None,
    }
}

/// How long (s) the engine lugs before it stalls: with too little throttle, and with the brake on.
pub const LUG_S: f32 = 0.45;
pub const BRAKED_S: f32 = 0.20;
/// The brake pedal counting as braking.
const BRAKING: f32 = 0.2;
const RELEASED_GAS: f32 = 0.05;
const ATTEMPT_GAS: f32 = 0.08;
const RESTART_GAS: f32 = 0.12;
const START_KMH: f32 = 1.5;
const ROLLING_KMH: f32 = 4.0;

/// What one tick knows.
#[derive(Clone, Copy, Debug)]
pub struct StallIn {
    /// The selected gear in either manual mode: -1 reverse, 0 neutral.
    pub gear: i32,
    /// The gear requested for a start, even if the gate is still waiting for the clutch.
    pub launch_gear: i32,
    /// A press on the driver's own clutch pedal only.
    pub pedal_in: bool,
    pub clutch_in: bool,
    pub gas: f32,
    pub brake: f32,
    /// The car's own speed (km/h, either sign); None: not known, nothing stalls.
    pub speed_kmh: Option<f32>,
    /// The clutch was let out slowly in 1st or reverse: the idle carries the car, no gas is needed.
    pub creeping: bool,
    pub dt_s: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StallEvent {
    Stalled,
    Restart,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stall {
    stalled: bool,
    /// The clutch or neutral was seen: a car entered with a gear already engaged does not stall at once.
    armed: bool,
    lug_s: f32,
    /// How long this lugging may last before it stalls.
    lug_max_s: f32,
    launch_ready: bool,
    has_rolled: bool,
    restart_ready: bool,
    starting_in_gear: bool,
}

impl Stall {
    pub fn stalled(&self) -> bool {
        self.stalled
    }

    pub fn starting_in_gear(&self) -> bool {
        self.starting_in_gear
    }

    /// How close the lugging engine is to stalling: 0 not lugging, up to 1.
    pub fn lugging(&self) -> f32 {
        if self.stalled || !(self.lug_max_s > 0.0) {
            return 0.0;
        }
        (self.lug_s / self.lug_max_s).clamp(0.0, 1.0)
    }

    /// Another vehicle or none: nothing carries over (the game crate lets go of the old car itself).
    pub fn reset(&mut self) {
        *self = Stall::default();
    }

    /// Leaving the manual driving modes restarts a stalled engine and clears the start interlock.
    pub fn off(&mut self) -> Option<StallEvent> {
        let was = self.stalled;
        self.reset();
        was.then_some(StallEvent::Restart)
    }

    pub fn update(&mut self, i: &StallIn) -> Option<StallEvent> {
        let free = i.clutch_in || i.gear == 0;
        let speed = i.speed_kmh.filter(|v| v.is_finite()).map(f32::abs);
        let stopped = speed.is_some_and(|v| v <= START_KMH);
        if speed.is_some_and(|v| v >= ROLLING_KMH) {
            self.has_rolled = true;
        } else if stopped && self.has_rolled {
            self.has_rolled = false;
            self.launch_ready = false;
        }
        self.launch_ready |= i.pedal_in;
        if self.stalled {
            self.restart_ready |= i.gas <= RELEASED_GAS;
            if self.restart_ready && i.gas >= RESTART_GAS {
                self.stalled = false;
                self.armed = free;
                self.restart_ready = false;
                // Start the engine on the gas pedal while keeping the drive
                // open until the driver uses the clutch or releases the gas.
                self.starting_in_gear = !i.pedal_in && i.launch_gear != 0;
                return Some(StallEvent::Restart);
            }
            return None;
        }
        if self.starting_in_gear {
            self.starting_in_gear = !i.pedal_in && i.launch_gear != 0 && i.gas > RELEASED_GAS;
            return None;
        }
        if stopped && i.launch_gear != 0 && !self.launch_ready && i.gas >= ATTEMPT_GAS {
            return Some(self.stop(i.gas));
        }
        if free {
            self.armed = true;
            self.lug_s = 0.0;
            return None;
        }
        let Some(speed) = speed else {
            self.lug_s = 0.0;
            return None;
        };
        let braking = i.brake > BRAKING;
        let enough_gas = i.creeping || gas_to_pull_away(i.gear).is_some_and(|g| i.gas >= g);
        if !self.armed || speed >= stall_below_kmh(i.gear) || (enough_gas && !braking) {
            self.lug_s = 0.0;
            return None;
        }
        // A hitch in our loop is not half a second of lugging.
        self.lug_s += i.dt_s.clamp(0.0, 0.05);
        self.lug_max_s = if braking { BRAKED_S } else { LUG_S };
        if self.lug_s >= self.lug_max_s {
            return Some(self.stop(i.gas));
        }
        None
    }

    fn stop(&mut self, gas: f32) -> StallEvent {
        self.stalled = true;
        self.lug_s = 0.0;
        self.launch_ready = false;
        self.restart_ready = gas <= RELEASED_GAS;
        StallEvent::Stalled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(gear: i32, clutch_in: bool, gas: f32, brake: f32, kmh: f32) -> StallIn {
        StallIn {
            gear,
            launch_gear: gear,
            pedal_in: clutch_in,
            clutch_in,
            gas,
            brake,
            speed_kmh: Some(kmh),
            creeping: false,
            dt_s: 0.01,
        }
    }

    fn run(s: &mut Stall, i: StallIn, secs: f32) -> Vec<StallEvent> {
        (0..(secs * 100.0).round() as u32).filter_map(|_| s.update(&i)).collect()
    }

    fn armed() -> Stall {
        let mut s = Stall::default();
        s.update(&tick(0, false, 0.0, 0.0, 0.0));
        s
    }

    #[test]
    fn releasing_the_clutch_at_a_standstill_without_gas_stalls() {
        let mut s = armed();
        assert!(run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 0.3).is_empty());
        assert_eq!(run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 0.3), [StallEvent::Stalled]);
    }

    #[test]
    fn enough_gas_pulls_away_and_higher_gears_need_more() {
        let mut s = armed();
        s.update(&tick(1, true, 0.0, 0.0, 0.0));
        assert!(run(&mut s, tick(1, false, 0.2, 0.0, 0.0), 2.0).is_empty());
        assert_eq!(run(&mut s, tick(3, false, 0.4, 0.0, 0.0), 1.0), [StallEvent::Stalled]);
        let mut s = armed();
        s.update(&tick(3, true, 0.0, 0.0, 0.0));
        assert!(run(&mut s, tick(3, false, 0.8, 0.0, 0.0), 2.0).is_empty());
        assert_eq!(run(&mut s, tick(5, false, 1.0, 0.0, 0.0), 1.0), [StallEvent::Stalled]);
    }

    #[test]
    fn braking_to_a_stop_without_declutching_stalls_quickly() {
        let mut s = armed();
        assert!(run(&mut s, tick(2, false, 0.0, 0.8, 30.0), 2.0).is_empty(), "still fast");
        assert_eq!(run(&mut s, tick(2, false, 0.0, 0.8, 5.0), 0.3), [StallEvent::Stalled]);
    }

    #[test]
    fn braking_with_the_clutch_in_does_not() {
        let mut s = armed();
        assert!(run(&mut s, tick(2, true, 0.0, 1.0, 0.0), 3.0).is_empty());
        assert!(run(&mut s, tick(0, false, 0.0, 1.0, 0.0), 3.0).is_empty());
    }

    #[test]
    fn reverse_stalls_like_first() {
        let mut s = armed();
        s.update(&tick(-1, true, 0.0, 0.0, 0.0));
        assert!(run(&mut s, tick(-1, false, 0.2, 0.0, 0.0), 2.0).is_empty());
        assert_eq!(run(&mut s, tick(-1, false, 0.0, 0.0, -1.0), 1.0), [StallEvent::Stalled]);
    }

    #[test]
    fn a_car_entered_in_gear_waits_for_the_clutch_or_neutral() {
        let mut s = Stall::default();
        assert!(run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 3.0).is_empty());
        s.update(&tick(1, true, 0.0, 0.0, 0.0));
        assert_eq!(run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 1.0), [StallEvent::Stalled]);
    }

    #[test]
    fn an_unknown_speed_never_stalls() {
        let mut s = armed();
        assert!(run(&mut s, StallIn { speed_kmh: None, ..tick(1, false, 0.0, 1.0, 0.0) }, 3.0).is_empty());
    }

    #[test]
    fn lugging_rises_until_the_stall_and_clears() {
        let mut s = armed();
        assert_eq!(s.lugging(), 0.0);
        run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 0.2);
        let early = s.lugging();
        run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 0.15);
        assert!(early > 0.0 && s.lugging() > early, "{early}");
        s.update(&tick(1, true, 0.0, 0.0, 0.0));
        assert_eq!(s.lugging(), 0.0);
        run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 1.0);
        assert!(s.stalled());
        assert_eq!(s.lugging(), 0.0);
    }

    #[test]
    fn creeping_needs_no_gas_but_the_brake_still_stalls() {
        let mut s = armed();
        assert!(run(&mut s, StallIn { creeping: true, ..tick(1, false, 0.0, 0.0, 0.0) }, 3.0).is_empty());
        assert_eq!(run(&mut s, StallIn { creeping: true, ..tick(1, false, 0.0, 0.8, 0.0) }, 0.3), [StallEvent::Stalled]);
    }

    #[test]
    fn a_hitch_does_not_stall() {
        let mut s = armed();
        assert_eq!(s.update(&StallIn { dt_s: 2.0, ..tick(1, false, 0.0, 0.0, 0.0) }), None);
    }

    #[test]
    fn the_throttle_restarts_even_in_gear_and_the_starter_does_not_launch_the_car() {
        let mut s = armed();
        let gas = tick(1, false, 0.5, 0.0, 0.0);
        assert_eq!(s.update(&gas), Some(StallEvent::Stalled));
        assert!(s.stalled());
        assert!(run(&mut s, gas, 1.0).is_empty(), "a held pedal does not keep cranking");
        s.update(&tick(1, false, 0.0, 0.0, 0.0));
        assert_eq!(s.update(&gas), Some(StallEvent::Restart));
        assert!(!s.stalled());
        assert!(s.starting_in_gear());
        assert!(run(&mut s, gas, 1.0).is_empty());
        s.update(&tick(1, true, 0.5, 0.0, 0.0));
        assert!(!s.starting_in_gear());
        assert!(run(&mut s, gas, 1.0).is_empty());
    }

    #[test]
    fn a_start_needs_a_clutch_cycle_even_with_the_lever_waiting_for_a_gear() {
        let mut s = Stall::default();
        let neutral = tick(0, false, 0.7, 0.0, 0.0);
        assert_eq!(s.update(&neutral), None);
        assert_eq!(s.update(&StallIn { launch_gear: 1, ..neutral }), Some(StallEvent::Stalled));
    }

    #[test]
    fn normal_shifts_can_pass_without_a_clutch_until_the_next_stop() {
        let mut s = Stall::default();
        s.update(&tick(1, true, 0.30, 0.0, 0.0));
        assert_eq!(s.update(&tick(1, false, 0.30, 0.0, 0.0)), None);
        assert_eq!(s.update(&tick(2, false, 0.30, 0.0, 45.0)), None);
        assert_eq!(s.update(&tick(1, false, 0.30, 0.0, 0.5)), Some(StallEvent::Stalled));
    }

    #[test]
    fn turning_the_option_off_restarts_a_stalled_engine_only() {
        let mut s = armed();
        assert_eq!(s.off(), None);
        let mut s = armed();
        run(&mut s, tick(1, false, 0.0, 0.0, 0.0), 1.0);
        assert_eq!(s.off(), Some(StallEvent::Restart));
    }
}
