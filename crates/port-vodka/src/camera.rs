//! The runtime publishes the current mount; VODKA asks for its pose at camera handoff.

use std::{sync::{Mutex, RwLock}, time::{Duration, Instant}};

use game_gta6_xbox_1021::{self as game, PlayerVehicle, VehicleKind};
use wheel_core::{camera::{Mount, View}, settings::Settings};

static MOUNT: RwLock<Option<Mount>> = RwLock::new(None);
const SEAT_GRACE: Duration = Duration::from_millis(350);
const RELOCATION_CONFIRM: Duration = Duration::from_millis(120);
type Pose = [[f32; 3]; 4];

#[derive(Clone, Copy)]
struct Sample {
    seat: PlayerVehicle,
    body: Pose,
    at: Instant,
}

static BODY: Mutex<Tracking> = Mutex::new(Tracking { last: None, candidate: None, last_driver: None });

#[derive(Default)]
struct Tracking {
    last: Option<Sample>,
    candidate: Option<Sample>,
    last_driver: Option<Instant>,
}

fn continuous(previous: Sample, next: Sample) -> bool {
    let seconds = next.at.saturating_duration_since(previous.at).as_secs_f32().min(0.20);
    let metres = 1.7 + 100.0 * seconds;
    let distance_sq: f32 = previous.body[3].iter().zip(next.body[3]).map(|(a, b)| (a - b).powi(2)).sum();
    let heading: f32 = previous.body[1].iter().zip(next.body[1]).map(|(a, b)| a * b).sum();
    distance_sq <= metres * metres && (seconds >= 0.08 || heading >= 0.0)
}

impl Tracking {
    fn frame(&mut self, seat: Option<PlayerVehicle>, in_play: bool, body: Option<Pose>, now: Instant) -> Option<Pose> {
        if let Some(seat) = seat {
            if !seat.driver || seat.kind != VehicleKind::Car {
                *self = Self::default();
                return None;
            }
            if self.last.is_some_and(|last| last.seat != seat) {
                *self = Self::default();
            }
            if in_play {
                self.last_driver = Some(now);
                return self.update(seat, body, now);
            }
        }

        // A single missing seat read or a transient pause flag must not show
        // the stock camera. An observed seat change clears the old mount above.
        self.candidate = None;
        if self.last_driver.is_some_and(|last| now.saturating_duration_since(last) < SEAT_GRACE) {
            return self.last.map(|last| last.body);
        }
        *self = Self::default();
        None
    }

    fn update(&mut self, seat: PlayerVehicle, body: Option<Pose>, now: Instant) -> Option<Pose> {
        if let Some(body) = body {
            let next = Sample { seat, body, at: now };
            let continuous_from_last = self.last.is_none_or(|last| {
                // Once a jump has been rejected, a growing time gap from the
                // last good pose must not make the same jump look legitimate.
                let at = self.candidate.map_or(now, |candidate| candidate.at);
                continuous(last, Sample { at, ..next })
            });
            if continuous_from_last {
                self.last = Some(next);
                self.candidate = None;
            } else if let Some(candidate) = self.candidate.filter(|candidate| continuous(*candidate, next)) {
                // Teleports can relocate the same vehicle. Require a consistent
                // new location, while an isolated bad sample never reaches the view.
                if now.saturating_duration_since(candidate.at) >= RELOCATION_CONFIRM {
                    self.last = Some(next);
                    self.candidate = None;
                }
            } else {
                self.candidate = Some(next);
            }
        }
        self.last.map(|last| last.body)
    }
}

fn vehicle_pose(mount: Option<Mount>) -> Option<[f32; 13]> {
    let mount = mount?;
    // Publisher and renderer can run on different threads. They must keep
    // the same last good vehicle transform through a missing sample.
    let mut track = BODY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let seat = game::player_vehicle();
    let in_play = game::game_in_play();
    let body = seat
        .filter(|v| in_play && v.driver && v.kind == VehicleKind::Car)
        .and_then(game::player::camera_body);
    track.frame(seat, in_play, body, Instant::now()).map(|body| mount.frame(body))
}

pub(crate) fn configure(settings: &Settings) {
    let mount = match settings.camera_view {
        View::Stock => None,
        View::Hood => Some(settings.hood_camera),
        View::Dashboard => Some(settings.dash_camera),
    };
    if let Ok(mut active) = MOUNT.write() {
        *active = mount;
        if mount.is_none() {
            *BODY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Tracking::default();
        }
    }
}

/// # Safety
/// A non-null `out` must point to `count` writable floats. On success writes the
/// right/forward/up rows, absolute world XYZ and a vertical FOV in degrees.
#[no_mangle]
pub unsafe extern "system" fn gta6_wheel_camera_v2(out: *mut f32, count: u32) -> u32 {
    if out.is_null() || count != 13 {
        return 0;
    }
    let mount = *MOUNT.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(frame) = vehicle_pose(mount) else { return 0 };
    // SAFETY: the caller provides exactly 13 writable floats.
    unsafe { std::ptr::copy_nonoverlapping(frame.as_ptr(), out, frame.len()) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_sample_holds_the_mount_without_reusing_the_pose_in_another_vehicle() {
        let now = Instant::now();
        let mut track = Tracking::default();
        assert_eq!(track.frame(Some(SEAT), true, Some(POSE), now), Some(POSE));
        assert_eq!(track.frame(Some(SEAT), true, None, now + Duration::from_millis(33)), Some(POSE));
        assert_eq!(track.frame(Some(PlayerVehicle { handle: 2, ..SEAT }), true, None, now), None);
    }

    const SEAT: PlayerVehicle = PlayerVehicle { ptr: 0x12340, handle: 1, driver: true, kind: VehicleKind::Car };
    const POSE: Pose = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [200.0, 300.0, 40.0]];

    #[test]
    fn a_brief_loss_of_seat_or_play_state_keeps_the_mount() {
        let now = Instant::now();
        let mut track = Tracking::default();
        track.frame(Some(SEAT), true, Some(POSE), now);
        assert_eq!(track.frame(None, true, None, now + Duration::from_millis(50)), Some(POSE));
        assert_eq!(track.frame(Some(SEAT), false, None, now + Duration::from_millis(100)), Some(POSE));
        assert_eq!(track.frame(None, true, None, now + SEAT_GRACE), None);
    }

    #[test]
    fn one_bad_pose_cannot_relocate_the_view_but_a_real_teleport_can() {
        let now = Instant::now();
        let mut track = Tracking::default();
        let mut remote = POSE;
        remote[3][1] -= 32.0;
        let mut next = POSE;
        next[3][1] += 0.5;
        track.update(SEAT, Some(POSE), now);
        assert_eq!(track.update(SEAT, Some(remote), now + Duration::from_millis(17)), Some(POSE));
        assert_eq!(track.update(SEAT, Some(next), now + Duration::from_millis(34)), Some(next));
        assert_eq!(track.update(SEAT, Some(remote), now + Duration::from_millis(51)), Some(next));
        assert_eq!(track.update(SEAT, Some(remote), now + Duration::from_millis(180)), Some(remote));
    }

    #[test]
    fn repeated_short_jump_does_not_become_valid_when_time_since_last_pose_grows() {
        let now = Instant::now();
        let mut track = Tracking::default();
        let mut behind = POSE;
        behind[3][1] -= 5.0;
        track.update(SEAT, Some(POSE), now);
        for ms in [16, 33, 50, 66, 83, 100, 116, 133] {
            assert_eq!(track.update(SEAT, Some(behind), now + Duration::from_millis(ms)), Some(POSE));
        }
        assert_eq!(track.update(SEAT, Some(behind), now + Duration::from_millis(150)), Some(behind));
    }
}
