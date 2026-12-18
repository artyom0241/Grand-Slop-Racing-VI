//! Estimate steering-rack torque from front tyre telemetry.
//! Vehicle Motion Engineering (Chalmers, 2025), §2.2.4.7 explains the lateral force and trail terms.
//! Contact forces and steering-axis geometry are not in the wheel sample. The lever arms below are estimates.

use crate::tyre::{deadband, TyreState, WheelRead, FORWARD_MIN_VLONG};

const REFERENCE_FRONT_LOAD_N: f32 = 8500.0;
const MECHANICAL_TRAIL_M: f32 = 0.025;
const PNEUMATIC_TRAIL_M: f32 = 0.050;
const SCRUB_RADIUS_M: f32 = 0.010;
const REFERENCE_TORQUE_NM: f32 = 420.0;

/// The sum of the two contact patches about their steering axes, normalized to a device-independent scale.
/// Positive torque pushes the rim to the right, matching the rest of the wheel model.
pub fn torque(state: &TyreState, wet: f32) -> f32 {
    let left = state.wheels[0].map_or(0.0, |w| wheel_torque(w, wet, 1.0));
    let right = state.wheels[1].map_or(0.0, |w| wheel_torque(w, wet, -1.0));
    (left + right) / REFERENCE_TORQUE_NM
}

fn wheel_torque(wheel: WheelRead, wet: f32, side: f32) -> f32 {
    if !wheel.on
        || wheel.gone
        || wheel.vlong <= FORWARD_MIN_VLONG
        || ![wheel.vlong, wheel.vlat, wheel.slipk, wheel.load].iter().all(|v| v.is_finite())
    {
        return 0.0;
    }

    // The sampled car saturates roughly in this slip range. Loose surfaces are given less grip
    // and a broader breakaway. The surface flag belongs to this wheel, so a verge affects one side at a time.
    let (grip, lateral_limit_deg) = if wheel.offroad { (0.65, 16.0_f32) } else { (1.0, 12.0_f32) };
    let slip_angle = deadband(wheel.vlat.atan2(wheel.vlong).to_degrees());
    let lateral = slip_angle.to_radians().tan() / lateral_limit_deg.to_radians().tan();
    let longitudinal = ((wheel.slipk.abs() - 0.035).max(0.0) / 0.65).copysign(wheel.slipk);
    let friction = wheel.load.clamp(0.0, REFERENCE_FRONT_LOAD_N) * grip * (1.0 - 0.35 * wet);
    let lateral_remaining = 1.0 - lateral.abs().min(1.0);
    let side_force = (1.0 - lateral_remaining.powi(3)).copysign(lateral);
    let long_force = (1.0 - (1.0 - longitudinal.abs().min(1.0)).powi(3)).copysign(longitudinal);
    // Clip lateral demand to the grip left under braking. Moderate longitudinal slip does not
    // collapse pneumatic trail on its own, so the measured increase in front load survives.
    let side_limit = (1.0 - long_force * long_force).max(0.0).sqrt();
    let lateral_force = friction * side_force.clamp(-side_limit, side_limit);
    let longitudinal_force = friction * long_force;
    let slip_loss = longitudinal_loss(wheel.slipk);
    let trail = MECHANICAL_TRAIL_M + PNEUMATIC_TRAIL_M * lateral_remaining.powi(2) * (1.0 - slip_loss);
    lateral_force * trail + side * longitudinal_force * SCRUB_RADIUS_M
}

fn longitudinal_loss(slip: f32) -> f32 {
    ((slip.abs() - 0.24) / 0.66).clamp(0.0, 1.0)
}

/// Steering support in units of the car's static front-axle load. Blend the measured load
/// with the direction of weight transfer inferred from the game's longitudinal acceleration.
/// Speed sampling is already smoothed by the player-vehicle tracker.
pub fn rolling_load(state: &TyreState, accel_kmh_s: f32) -> f32 {
    let mut front = 0.0;
    let mut grip = 0.0;
    let mut contacts = 0;
    for w in state.wheels[..2].iter().flatten().filter(|w| w.on && !w.gone && w.load.is_finite() && w.load > 0.0) {
        let slip = if w.slipk.is_finite() { w.slipk } else { 0.0 };
        let surface = if w.offroad { 0.72 } else { 1.0 };
        let grip_fraction = surface * (1.0 - 0.75 * longitudinal_loss(slip));
        front += w.load;
        grip += w.load * grip_fraction;
        contacts += 1;
    }
    if front <= 0.0 {
        return 0.0;
    }
    let g = if accel_kmh_s.is_finite() { (accel_kmh_s / 35.304).clamp(-1.15, 1.0) } else { 0.0 };
    let longitudinal = (1.0 - 0.46 * g) * (contacts as f32 * 0.5);
    let load = if state.static_front_n > 0.0 && state.static_front_n.is_finite() {
        (front / state.static_front_n).clamp(0.0, 1.65) * 0.68 + longitudinal * 0.32
    } else {
        longitudinal
    };
    load * (grip / front)
}

/// Signed exponential compression in normalized torque units.
pub fn compress(torque: f32) -> f32 {
    (-(-torque.abs()).exp_m1()).copysign(torque)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tyre::test_state;

    #[test]
    fn the_rack_gets_heavier_then_lightens_and_the_sign_follows_the_fronts() {
        let gentle = torque(&test_state(65.0, 2.0), 0.0);
        let loaded = torque(&test_state(65.0, 5.0), 0.0);
        let sliding = torque(&test_state(65.0, 22.0), 0.0);
        assert!(0.0 < gentle && gentle < loaded && sliding < loaded);
        assert!(sliding > loaded * 0.4, "caster trail still gives a residual force");
        assert_eq!(torque(&test_state(65.0, -5.0), 0.0), -loaded);
        assert_eq!(torque(&test_state(65.0, 0.0), 0.0), 0.0);
    }

    #[test]
    fn each_front_contact_and_its_grip_count_independently() {
        let road = test_state(65.0, 5.0);
        let full = torque(&road, 0.0);
        let mut car = road;
        car.wheels[0].as_mut().unwrap().offroad = true;
        let split = torque(&car, 0.0);
        car.wheels[1].as_mut().unwrap().offroad = true;
        assert!(torque(&car, 0.0) < split && split < full);
        assert!(torque(&road, 1.0) < full);

        car = road;
        car.wheels[0].as_mut().unwrap().on = false;
        assert_eq!(torque(&car, 0.0), full / 2.0);
        car.wheels[1].as_mut().unwrap().vlat = f32::NAN;
        assert_eq!(torque(&car, 0.0), 0.0);
    }

    #[test]
    fn locking_the_front_lightens_it_and_one_sided_braking_pulls_to_that_side() {
        let mut car = test_state(65.0, 5.0);
        let rolling = torque(&car, 0.0);
        for wheel in car.wheels[..2].iter_mut().flatten() {
            wheel.slipk = -1.0;
        }
        assert!(torque(&car, 0.0).abs() < rolling * 0.5);
        let mut car = test_state(65.0, 0.0);
        car.wheels[0].as_mut().unwrap().slipk = -0.4;
        assert!(torque(&car, 0.0) < 0.0);
        car.wheels.swap(0, 1);
        assert!(torque(&car, 0.0) > 0.0);
        car.wheels[0].as_mut().unwrap().slipk = -0.4;
        assert_eq!(torque(&car, 0.0), 0.0);
        car.wheels[1].as_mut().unwrap().vlong = -18.0;
        car.wheels[0].as_mut().unwrap().vlong = -18.0;
        assert_eq!(torque(&car, 0.0), 0.0);
    }

    #[test]
    fn compression_retains_small_forces_and_has_headroom_for_large_ones() {
        assert_eq!(compress(0.0), 0.0);
        assert_eq!(compress(-0.5), -compress(0.5));
        assert!((compress(0.001) - 0.001).abs() < 0.000001);
        assert!(compress(2.0) > compress(1.0) && compress(2.0) < 1.0);
    }
}
