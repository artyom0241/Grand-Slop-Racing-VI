//! Press-to-bind: the controls the in-game menu can assign, the detection of "the axis that moved" or "the button
//! that was pressed" across the connected devices, and the ini lines an assignment writes. Pure.

use crate::devices::pick_aux;
use crate::dinput::{pick, Dev};
use crate::menu::{Lang, Row, Tone};
use crate::settings::{Axis, AxisMap, Settings};
use crate::types::RawWheel;

/// What can be assigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Steer,
    Gas,
    Brake,
    Clutch,
    Handbrake,
    HandbrakeButton,
    /// A position of the H-shifter, by its place in `shifter` (0 = R, 1..=6).
    Gear(usize),
    PaddleUp,
    PaddleDown,
    /// The turn signals: the game has them on the pad's D-pad, so these are entries of `buttons`.
    IndicatorLeft,
    IndicatorRight,
}

/// The bind page's rows, in order.
pub const TARGETS: [Target; 17] = [
    Target::Steer,
    Target::Gas,
    Target::Brake,
    Target::Clutch,
    Target::Handbrake,
    Target::HandbrakeButton,
    Target::Gear(0),
    Target::Gear(1),
    Target::Gear(2),
    Target::Gear(3),
    Target::Gear(4),
    Target::Gear(5),
    Target::Gear(6),
    Target::PaddleUp,
    Target::PaddleDown,
    Target::IndicatorLeft,
    Target::IndicatorRight,
];

impl Target {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Target::Steer => ("Direction", "Steering"),
            Target::Gas => ("Accélérateur", "Throttle"),
            Target::Brake => ("Frein", "Brake"),
            Target::Clutch => ("Embrayage", "Clutch"),
            Target::Handbrake => ("Frein à main", "Handbrake"),
            Target::HandbrakeButton => ("Bouton de frein à main", "Handbrake button"),
            Target::Gear(0) => ("Marche arrière", "Reverse"),
            Target::Gear(1) => ("1re", "1st"),
            Target::Gear(2) => ("2e", "2nd"),
            Target::Gear(3) => ("3e", "3rd"),
            Target::Gear(4) => ("4e", "4th"),
            Target::Gear(5) => ("5e", "5th"),
            Target::Gear(_) => ("6e", "6th"),
            Target::PaddleUp => ("Palette +", "Upshift paddle"),
            Target::PaddleDown => ("Palette -", "Downshift paddle"),
            Target::IndicatorLeft => ("Clignotant gauche", "Left indicator"),
            Target::IndicatorRight => ("Clignotant droit", "Right indicator"),
        }
    }

    /// The pad button a wheel button assigned here is sent to the game as.
    fn pad_button(self) -> Option<(u16, &'static str)> {
        match self {
            Target::IndicatorLeft => Some((crate::shaping::DPAD_LEFT, "LEFT")),
            Target::IndicatorRight => Some((crate::shaping::DPAD_RIGHT, "RIGHT")),
            _ => None,
        }
    }

    /// The hint while selected, and while waiting for the control.
    fn hints(self) -> ((&'static str, &'static str), (&'static str, &'static str)) {
        match self {
            Target::Steer => (
                ("A : assigner l'axe de direction du volant", "A: assign the wheel's steering axis"),
                ("Tournez le volant à DROITE...", "Turn the wheel RIGHT..."),
            ),
            Target::Gas | Target::Brake | Target::Clutch => (
                ("A : assigner, gauche : effacer. Les 3 pédales partagent un périphérique", "A: assign, left: clear. The 3 pedals share one device"),
                ("Pédales relâchées, puis enfoncez celle-ci à fond...", "Pedals up, then press this one fully..."),
            ),
            Target::Handbrake => (
                ("A : assigner un axe ou un bouton, gauche : effacer", "A: assign an axis or a button, left: clear"),
                ("Tirez le frein à main...", "Pull the handbrake..."),
            ),
            Target::HandbrakeButton => (
                ("A : assigner un bouton, gauche : effacer", "A: assign a button, left: clear"),
                ("Appuyez sur le bouton du frein à main...", "Press the handbrake button..."),
            ),
            Target::Gear(_) => (
                ("A : assigner, gauche : effacer", "A: assign, left: clear"),
                ("Point mort, puis engagez cette vitesse...", "Neutral, then select this gear..."),
            ),
            Target::PaddleUp | Target::PaddleDown => (
                ("A : assigner, gauche : effacer. Les deux boutons partagent un périphérique", "A: assign, left: clear. Both directions share a device"),
                ("Actionnez la palette ou le levier séquentiel...", "Press the paddle or move the sequential lever..."),
            ),
            Target::IndicatorLeft | Target::IndicatorRight => (
                ("A : assigner, gauche : effacer", "A: assign, left: clear"),
                ("Appuyez sur le bouton du volant...", "Press the button on the wheel..."),
            ),
        }
    }

    /// How far (of 0..65535) an axis must move to be taken; `None`: no axis can be assigned here.
    fn axis_travel(self) -> Option<i64> {
        match self {
            // About a quarter turn and more on a 900-degree wheel.
            Target::Steer => Some(16_000),
            // Over half the range: an axis that reads centred until first touched and then jumps to its rest does
            // not count.
            Target::Gas | Target::Brake | Target::Clutch | Target::Handbrake => Some(36_000),
            _ => None,
        }
    }

    fn takes_button(self) -> bool {
        matches!(self, Target::Handbrake | Target::HandbrakeButton | Target::Gear(_) | Target::PaddleUp | Target::PaddleDown | Target::IndicatorLeft | Target::IndicatorRight)
    }

    /// Read from the wheel only (no device setting of its own).
    fn wheel_only(self) -> bool {
        matches!(self, Target::Steer | Target::IndicatorLeft | Target::IndicatorRight)
    }
}

/// One device's read this tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub dev: Dev,
    /// It is the wheel.
    pub wheel: bool,
    pub raw: RawWheel,
}

/// What was moved or pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Axis(AxisMap),
    /// 1-based, as in the ini.
    Button(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub dev: Dev,
    pub wheel: bool,
    pub control: Control,
}

/// Nothing is looked at for this long after the start: the press that asked for the assignment is let go.
pub const SETTLE_MS: u64 = 500;
/// An axis must stay past its travel this long: a spike is not a press.
pub const AXIS_HOLD_MS: u64 = 150;
/// An assignment nobody completes is given up after this long.
pub const TIMEOUT_MS: u64 = 20_000;

const AXES: [Axis; 8] = [Axis::X, Axis::Y, Axis::Z, Axis::Rx, Axis::Ry, Axis::Rz, Axis::Slider0, Axis::Slider1];

fn axis_name(a: Axis) -> &'static str {
    match a {
        Axis::X => "X",
        Axis::Y => "Y",
        Axis::Z => "Z",
        Axis::Rx => "Rx",
        Axis::Ry => "Ry",
        Axis::Rz => "Rz",
        Axis::Slider0 => "Slider0",
        Axis::Slider1 => "Slider1",
        Axis::None => "None",
    }
}

fn axis_text(m: AxisMap) -> String {
    format!("{}{}", axis_name(m.axis), if m.invert { "-" } else { "" })
}

/// One assignment under way.
#[derive(Clone, Debug)]
pub struct Capture {
    target: Target,
    started_ms: u64,
    desktop: bool,
    /// Per device seen: its read when first looked at (the rest position, the buttons already held).
    base: Vec<Source>,
    /// The axis past its travel: device, axis index, sign and since when.
    candidate: Option<(Dev, usize, bool, u64)>,
    /// Some USB handbrakes report a button at the end of an analog stroke.
    /// Give the axis a chance to complete before accepting that button.
    pending_button: Option<(Found, u64)>,
}

impl Capture {
    pub fn new(target: Target, now_ms: u64) -> Capture {
        Capture { target, started_ms: now_ms, desktop: false, base: Vec::new(), candidate: None, pending_button: None }
    }

    pub fn desktop(target: Target, now_ms: u64) -> Capture {
        Capture { desktop: true, ..Capture::new(target, now_ms) }
    }

    pub fn timed_out(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.started_ms) >= TIMEOUT_MS
    }

    /// One tick with every device's read. `s`: the current settings (the steering axis is never taken for a pedal).
    pub fn update(&mut self, sources: &[Source], s: &Settings, now_ms: u64) -> Option<Found> {
        if now_ms.saturating_sub(self.started_ms) < SETTLE_MS {
            return None;
        }
        let t = self.target;
        let mut best: Option<(i64, &Source, usize, bool)> = None;
        let mut new = Vec::new();
        let desktop = self.desktop;
        for src in sources.iter().filter(|x| x.wheel || !t.wheel_only() || (desktop && t == Target::Steer && x.dev.ffb)) {
            let Some(b) = self.base.iter_mut().find(|b| b.dev == src.dev) else {
                new.push(src.clone());
                continue;
            };
            if t.takes_button() {
                let rose = src.raw.buttons & !b.raw.buttons;
                if rose != 0 {
                    if let Ok(n) = u8::try_from(rose.trailing_zeros() + 1) {
                        let found = Found { dev: src.dev.clone(), wheel: src.wheel, control: Control::Button(n) };
                        if desktop && t == Target::Handbrake {
                            self.pending_button.get_or_insert((found, now_ms));
                        } else {
                            return Some(found);
                        }
                    }
                }
            }
            // A button held at the start and let go counts when pressed again.
            b.raw.buttons &= src.raw.buttons;
            let Some(travel) = t.axis_travel() else { continue };
            // About 82° of a 900° rim instead of requiring a near quarter-turn in the older binding menu.
            let travel = if desktop && t == Target::Steer { 6000 } else { travel };
            for (i, (&v, &r)) in src.raw.axes.iter().zip(&b.raw.axes).enumerate() {
                if t != Target::Steer && src.wheel && AXES.get(i) == Some(&s.axis_steer.axis) {
                    continue;
                }
                let d = i64::from(v) - i64::from(r);
                if d.abs() >= travel && best.is_none_or(|x| d.abs() > x.0) {
                    best = Some((d.abs(), src, i, d < 0));
                }
            }
        }
        self.base.extend(new);
        let Some((_, src, i, down)) = best else {
            self.candidate = None;
            return self.pending_button.as_ref()
                .filter(|(_, since)| now_ms.saturating_sub(*since) >= AXIS_HOLD_MS * 2)
                .map(|(found, _)| found.clone());
        };
        match &self.candidate {
            Some((dev, axis, old_down, since)) if *dev == src.dev && *axis == i && *old_down == down => {
                if now_ms.saturating_sub(*since) < AXIS_HOLD_MS {
                    return None;
                }
            }
            _ => {
                self.candidate = Some((src.dev.clone(), i, down, now_ms));
                return None;
            }
        }
        let axis = AXES.get(i).copied()?;
        Some(Found { dev: src.dev.clone(), wheel: src.wheel, control: Control::Axis(AxisMap { axis, invert: down }) })
    }
}

/// How the found device is written in a `*_device` key: empty for the wheel, its name when the name alone leads back
/// to it, else its `VID_xxxx&PID_xxxx`.
pub fn device_text(found: &Found, sources: &[Source]) -> String {
    if found.wheel {
        return String::new();
    }
    let devs: Vec<Dev> = sources.iter().map(|x| x.dev.clone()).collect();
    let wheel = sources.iter().position(|x| x.wheel);
    let name = found.dev.name.trim();
    let unique = !name.is_empty()
        && devs.iter().filter(|d| d.name.to_lowercase().contains(&name.to_lowercase())).count() == 1
        && pick_aux(&devs, name, wheel).and_then(|i| devs.get(i)) == Some(&found.dev);
    if unique {
        name.to_owned()
    } else {
        format!("VID_{:04X}&PID_{:04X}", found.dev.vidpid.0, found.dev.vidpid.1)
    }
}

/// Produce desktop edits, using the current device selector when it still points to the same hardware.
pub fn assign_desktop(target: Target, found: &Found, sources: &[Source], s: &Settings) -> Vec<(&'static str, String)> {
    let devices: Vec<_> = sources.iter().map(|source| source.dev.clone()).collect();
    if target == Target::Steer {
        let mut edits = assign(target, found, "", s);
        if edits.is_empty() {
            return edits;
        }
        let (vid, pid) = found.dev.vidpid;
        let selector = if vid != 0 && pid != 0 && devices.iter().filter(|d| d.vidpid == (vid, pid)).count() == 1 {
            format!("VID_{vid:04X}&PID_{pid:04X}")
        } else {
            let name = found.dev.name.trim();
            if name.is_empty() || devices.iter().filter(|d| d.name.to_lowercase().contains(&name.to_lowercase())).count() != 1
                || pick(&devices, name).and_then(|i| devices.get(i)) != Some(&found.dev)
            {
                return Vec::new();
            }
            name.to_owned()
        };
        edits.push(("device", selector));
        return edits;
    }

    let previous = match target {
        Target::Gas | Target::Brake | Target::Clutch => &s.pedals_device,
        Target::Handbrake | Target::HandbrakeButton => &s.handbrake_device,
        Target::PaddleUp | Target::PaddleDown => &s.paddles_device,
        Target::Gear(_) => &s.shifter_device,
        _ => return Vec::new(),
    };
    let wheel = sources.iter().position(|source| source.wheel);
    let previous_index = if previous.trim().is_empty() { wheel } else { pick_aux(&devices, previous, wheel) };
    let selector = if previous_index.and_then(|i| devices.get(i)) == Some(&found.dev) {
        previous.clone()
    } else {
        device_text(found, sources)
    };
    assign(target, found, &selector, s)
}

/// The `buttons` value without what sends `bit`, and with `add` (that wheel button, to that name) if given.
fn buttons_text(s: &Settings, bit: u16, add: Option<(u8, &str)>) -> String {
    const NAMES: [(u16, &str); 14] = [
        (0x1000, "A"), (0x2000, "B"), (0x4000, "X"), (0x8000, "Y"), (0x0100, "LB"), (0x0200, "RB"), (0x0040, "L3"),
        (0x0080, "R3"), (0x0001, "UP"), (0x0002, "DOWN"), (0x0004, "LEFT"), (0x0008, "RIGHT"), (0x0010, "MENU"), (0x0020, "VIEW"),
    ];
    let mut out: Vec<String> = s
        .buttons
        .iter()
        .filter(|&&(n, b)| b != bit && add.is_none_or(|(new, _)| new != n))
        .filter_map(|&(n, b)| NAMES.iter().find(|x| x.0 == b).map(|x| format!("{n}={}", x.1)))
        .collect();
    out.extend(add.map(|(n, name)| format!("{n}={name}")));
    out.join(",")
}

fn join(list: &[u8; 7]) -> String {
    list.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}

/// The ini lines that assign `found` to `target`; empty if it does not fit the target.
pub fn assign(target: Target, found: &Found, device: &str, s: &Settings) -> Vec<(&'static str, String)> {
    let d = device.to_owned();
    match (target, found.control) {
        (Target::Steer, Control::Axis(m)) => vec![("steer", axis_text(m))],
        (Target::Gas, Control::Axis(m)) => vec![("pedals_device", d), ("gas", axis_text(m))],
        (Target::Brake, Control::Axis(m)) => vec![("pedals_device", d), ("brake", axis_text(m))],
        (Target::Clutch, Control::Axis(m)) => vec![("pedals_device", d), ("clutch", axis_text(m))],
        (Target::Handbrake, Control::Axis(m)) => {
            vec![("handbrake_device", d), ("handbrake", axis_text(m)), ("handbrake_button", "0".to_owned())]
        }
        (Target::Handbrake, Control::Button(n)) => {
            vec![("handbrake_device", d), ("handbrake", "None".to_owned()), ("handbrake_button", n.to_string())]
        }
        (Target::HandbrakeButton, Control::Button(n)) => {
            let mut edits = vec![("handbrake_device", d), ("handbrake_button", n.to_string())];
            if device != s.handbrake_device {
                edits.push(("handbrake", "None".to_owned()));
            }
            edits
        }
        (Target::Gear(i), Control::Button(n)) => {
            // Another device: the other positions' numbers were the old one's.
            let mut list = if s.shifter_device == d { s.shifter } else { [0; 7] };
            let Some(slot) = list.get_mut(i) else { return Vec::new() };
            *slot = n;
            vec![("shifter_device", d), ("shifter", join(&list))]
        }
        (Target::PaddleUp | Target::PaddleDown, Control::Button(n)) => {
            let (key, other) = if target == Target::PaddleUp {
                ("paddle_up", "paddle_down")
            } else {
                ("paddle_down", "paddle_up")
            };
            let changed_device = d != s.paddles_device;
            let mut edits = vec![("paddles_device", d), (key, n.to_string())];
            if changed_device {
                edits.push((other, "0".to_owned()));
            }
            edits
        }
        (Target::IndicatorLeft | Target::IndicatorRight, Control::Button(n)) => match target.pad_button() {
            Some((bit, name)) => vec![("buttons", buttons_text(s, bit, Some((n, name))))],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The ini lines that clear `target`; empty for the steering (it cannot be unassigned).
pub fn clear(target: Target, s: &Settings) -> Vec<(&'static str, String)> {
    let none = || "None".to_owned();
    let zero = || "0".to_owned();
    match target {
        Target::Steer => Vec::new(),
        Target::Gas => vec![("gas", none())],
        Target::Brake => vec![("brake", none())],
        Target::Clutch => vec![("clutch", none())],
        Target::Handbrake => vec![("handbrake", none()), ("handbrake_button", zero())],
        Target::HandbrakeButton => vec![("handbrake_button", zero())],
        Target::Gear(i) => {
            let mut list = s.shifter;
            let Some(slot) = list.get_mut(i) else { return Vec::new() };
            *slot = 0;
            vec![("shifter", join(&list))]
        }
        Target::PaddleUp => vec![("paddle_up", zero())],
        Target::PaddleDown => vec![("paddle_down", zero())],
        Target::IndicatorLeft | Target::IndicatorRight => {
            t_clear(target, s)
        }
    }
}

fn t_clear(target: Target, s: &Settings) -> Vec<(&'static str, String)> {
    target.pad_button().map(|(bit, _)| vec![("buttons", buttons_text(s, bit, None))]).unwrap_or_default()
}

fn value_text(t: Target, s: &Settings, lang: Lang) -> String {
    let fr = lang == Lang::Fr;
    let axis = |m: AxisMap| if m.axis == Axis::None { None } else { Some(axis_text(m)) };
    let button = |n: u8| (n != 0).then(|| format!("{} {n}", if fr { "bouton" } else { "button" }));
    let (control, device) = match t {
        Target::Steer => (axis(s.axis_steer), s.device.as_str()),
        Target::Gas => (axis(s.axis_gas), s.pedals_device.as_str()),
        Target::Brake => (axis(s.axis_brake), s.pedals_device.as_str()),
        Target::Clutch => (axis(s.axis_clutch), s.pedals_device.as_str()),
        Target::Handbrake => (axis(s.axis_handbrake).or_else(|| button(s.handbrake_button)), s.handbrake_device.as_str()),
        Target::HandbrakeButton => (button(s.handbrake_button), s.handbrake_device.as_str()),
        Target::Gear(i) => (s.shifter.get(i).and_then(|&n| button(n)), s.shifter_device.as_str()),
        Target::PaddleUp => (button(s.paddle_up), s.paddles_device.as_str()),
        Target::PaddleDown => (button(s.paddle_down), s.paddles_device.as_str()),
        Target::IndicatorLeft | Target::IndicatorRight => {
            let bit = t.pad_button().map_or(0, |x| x.0);
            (s.buttons.iter().find(|x| x.1 == bit).and_then(|x| button(x.0)), "")
        }
    };
    match control {
        None => "-".to_owned(),
        Some(c) if device.is_empty() => c,
        Some(c) => {
            let short: String = device.chars().take(16).collect();
            format!("{c} · {short}")
        }
    }
}

/// The bind page's rows. `waiting`: the target an assignment is under way for.
pub fn rows(s: &Settings, lang: Lang, waiting: Option<Target>) -> Vec<Row> {
    let tr = |(fr, en): (&'static str, &'static str)| if lang == Lang::Fr { fr } else { en };
    TARGETS
        .iter()
        .map(|&t| {
            let (idle, busy) = t.hints();
            let on = waiting == Some(t);
            Row {
                sub: None,
                label: tr(t.label()),
                value: if on { "...".to_owned() } else { value_text(t, s, lang) },
                hint: tr(if on { busy } else { idle }),
                tone: if on { Tone::On } else { Tone::Plain },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(name: &str, wheel: bool, axes: [i32; 8], buttons: u128) -> Source {
        let vid = if wheel { 1 } else { 2 };
        Source { dev: Dev { name: name.into(), ffb: wheel, vidpid: (vid, 3) }, wheel, raw: RawWheel { axes, buttons, pov: None } }
    }

    fn rest(buttons: u128) -> Vec<Source> {
        vec![src("Base", true, [32768, 0, 0, 0, 0, 0, 0, 0], buttons), src("Pedals", false, [0, 65535, 0, 0, 0, 0, 0, 0], 0)]
    }

    /// Runs a capture: `rest` until past the settle time, then `then` held for a second.
    fn run(t: Target, rest: &[Source], then: &[Source]) -> Option<Found> {
        let s = Settings::default();
        let mut c = Capture::new(t, 0);
        assert_eq!(c.update(rest, &s, SETTLE_MS), None, "the baseline");
        (1..250).find_map(|k| c.update(then, &s, SETTLE_MS + k * 4))
    }

    fn axis(axis: Axis, invert: bool) -> Control {
        Control::Axis(AxisMap { axis, invert })
    }

    #[test]
    fn a_pedal_is_found_on_its_device_with_its_direction() {
        let mut p = rest(0);
        p[1].raw.axes[0] = 60000;
        let f = run(Target::Gas, &rest(0), &p).unwrap();
        assert_eq!((f.dev.name.as_str(), f.wheel, f.control), ("Pedals", false, axis(Axis::X, false)));
        let mut p = rest(0);
        p[1].raw.axes[1] = 3000;
        assert_eq!(run(Target::Brake, &rest(0), &p).unwrap().control, axis(Axis::Y, true));
    }

    #[test]
    fn small_moves_spikes_and_a_jump_from_centre_are_not_taken() {
        let mut p = rest(0);
        p[1].raw.axes[0] = 30000;
        assert_eq!(run(Target::Gas, &rest(0), &p), None);
        let mut centred = rest(0);
        centred[1].raw.axes[2] = 32767;
        assert_eq!(run(Target::Gas, &centred, &rest(0)), None, "centre to rest");
        let s = Settings::default();
        let mut c = Capture::new(Target::Gas, 0);
        c.update(&rest(0), &s, SETTLE_MS);
        let mut spike = rest(0);
        spike[1].raw.axes[0] = 65535;
        assert_eq!(c.update(&spike, &s, 600), None);
        assert_eq!(c.update(&rest(0), &s, 604), None);
        assert_eq!(c.update(&spike, &s, 900), None, "the hold starts over");
    }

    #[test]
    fn nothing_is_looked_at_while_settling() {
        let s = Settings::default();
        let mut c = Capture::new(Target::PaddleUp, 1000);
        assert_eq!(c.update(&rest(0), &s, 1100), None);
        assert_eq!(c.update(&rest(1), &s, 1200), None);
        assert!(c.base.is_empty());
    }

    #[test]
    fn the_steering_is_the_wheels_and_is_never_a_pedal() {
        let mut p = rest(0);
        p[0].raw.axes[0] = 65535;
        p[1].raw.axes[0] = 65535;
        assert_eq!(run(Target::Steer, &rest(0), &p).map(|f| (f.wheel, f.control)), Some((true, axis(Axis::X, false))));
        let mut left = rest(0);
        left[0].raw.axes[0] = 10000;
        assert_eq!(run(Target::Steer, &rest(0), &left).unwrap().control, axis(Axis::X, true));
        let mut turned = rest(0);
        turned[0].raw.axes[0] = 0;
        assert_eq!(run(Target::Gas, &[src("Base", true, [65535; 8], 0)], &[src("Base", true, [0, 65535, 65535, 65535, 65535, 65535, 65535, 65535], 0)]), None);
        let _ = turned;
    }

    #[test]
    fn a_button_is_taken_on_its_press_not_while_already_held() {
        assert_eq!(run(Target::PaddleUp, &rest(0b100), &rest(0b100)), None);
        assert_eq!(run(Target::PaddleUp, &rest(0b100), &rest(0b10100)).unwrap().control, Control::Button(5));
        let s = Settings::default();
        let mut c = Capture::new(Target::Gear(2), 0);
        c.update(&rest(0b100), &s, SETTLE_MS);
        assert_eq!(c.update(&rest(0), &s, 600), None);
        assert_eq!(c.update(&rest(0b100), &s, 604).unwrap().control, Control::Button(3), "let go, pressed again");
    }

    #[test]
    fn the_sequential_shifter_can_be_assigned_to_an_external_device() {
        let mut p = rest(0);
        p[1].raw.buttons = 1;
        let found = run(Target::PaddleDown, &rest(0), &p).unwrap();
        assert!(!found.wheel);
        let (s, _) = Settings::parse("paddle_up = 3");
        assert_eq!(
            assign(Target::PaddleDown, &found, "SIMAKER Shifter", &s),
            [("paddles_device", "SIMAKER Shifter".into()), ("paddle_down", "1".into()), ("paddle_up", "0".into())]
        );
        assert!(run(Target::IndicatorLeft, &rest(0), &p).is_none(), "indicators still bind to the wheel only");
        assert_eq!(run(Target::Handbrake, &rest(0), &p).unwrap().control, Control::Button(1));
    }

    #[test]
    fn an_indicator_is_an_entry_of_buttons_and_leaves_the_others_alone() {
        let mut s = Settings::default();
        s.set("buttons", "1=A,7=LEFT,9=B").unwrap();
        let found = |n| Found { dev: rest(0)[0].dev.clone(), wheel: true, control: Control::Button(n) };
        let e = assign(Target::IndicatorLeft, &found(5), "", &s);
        assert_eq!(e, vec![("buttons", "1=A,9=B,5=LEFT".to_owned())]);
        s.set("buttons", &e[0].1).unwrap();
        let e = assign(Target::IndicatorRight, &found(9), "", &s);
        assert_eq!(e, vec![("buttons", "1=A,5=LEFT,9=RIGHT".to_owned())], "a button does one thing");
        s.set("buttons", &e[0].1).unwrap();
        assert_eq!(value_text(Target::IndicatorRight, &s, Lang::En), "button 9");
        assert_eq!(clear(Target::IndicatorLeft, &s), vec![("buttons", "1=A,9=RIGHT".to_owned())]);
    }

    #[test]
    fn a_capture_times_out() {
        let c = Capture::new(Target::Gas, 1000);
        assert!(!c.timed_out(1000 + TIMEOUT_MS - 1));
        assert!(c.timed_out(1000 + TIMEOUT_MS));
    }

    #[test]
    fn desktop_steering_can_select_a_new_base_by_vidpid_and_detect_polarity() {
        let s = Settings::default();
        let mut neutral = rest(0);
        let mut second = src("New Base", false, [32768; 8], 0);
        second.dev.ffb = true;
        second.dev.vidpid = (0x346e, 0x0007);
        neutral.push(second);
        let mut moved = neutral.clone();
        moved[1].raw.axes[1] = 0; // A larger input from the pedals must not win.
        moved[2].raw.axes[0] = 26000;
        let mut capture = Capture::desktop(Target::Steer, 0);
        assert!(capture.update(&neutral, &s, SETTLE_MS).is_none());
        assert!(capture.update(&moved, &s, SETTLE_MS + 5).is_none());
        let found = capture.update(&moved, &s, SETTLE_MS + 5 + AXIS_HOLD_MS).unwrap();
        assert_eq!(found.dev.name, "New Base");
        assert_eq!(
            assign_desktop(Target::Steer, &found, &moved, &s),
            [("steer", "X-".into()), ("device", "VID_346E&PID_0007".into())]
        );
    }

    #[test]
    fn desktop_handbrake_prefers_its_axis_and_can_bind_only_its_button() {
        let s = Settings::default();
        let neutral = rest(0);
        let mut pulled = neutral.clone();
        pulled[1].raw.axes[1] = 0;
        pulled[1].raw.buttons = 2;
        let mut capture = Capture::desktop(Target::Handbrake, 0);
        capture.update(&neutral, &s, SETTLE_MS);
        assert!(capture.update(&pulled, &s, SETTLE_MS + 4).is_none());
        let found = capture.update(&pulled, &s, SETTLE_MS + 4 + AXIS_HOLD_MS).unwrap();
        assert_eq!(found.control, axis(Axis::Y, true));
        let mut capture = Capture::desktop(Target::HandbrakeButton, 0);
        capture.update(&neutral, &s, SETTLE_MS);
        assert_eq!(capture.update(&pulled, &s, SETTLE_MS + 4).unwrap().control, Control::Button(2));
        pulled[1].raw.axes = neutral[1].raw.axes;
        let mut capture = Capture::desktop(Target::Handbrake, 0);
        capture.update(&neutral, &s, SETTLE_MS);
        assert!(capture.update(&pulled, &s, SETTLE_MS + 4).is_none());
        assert_eq!(capture.update(&pulled, &s, SETTLE_MS + 4 + AXIS_HOLD_MS * 2).unwrap().control, Control::Button(2));
    }

    #[test]
    fn desktop_keeps_existing_device_selector_and_other_h_pattern_gears() {
        let mut sources = rest(0);
        sources[1].dev.vidpid = (0x346e, 0x3456);
        let found = Found { dev: sources[1].dev.clone(), wheel: false, control: Control::Button(7) };
        let (s, warnings) = Settings::parse("shifter_device = VID_346E&PID_3456\nshifter = 1,2,3,4,5,6,0\nhandbrake_device = pedals\nhandbrake = Y-");
        assert!(warnings.is_empty());
        assert_eq!(
            assign_desktop(Target::Gear(6), &found, &sources, &s),
            [("shifter_device", "VID_346E&PID_3456".into()), ("shifter", "1,2,3,4,5,6,7".into())]
        );
        assert_eq!(
            assign_desktop(Target::HandbrakeButton, &found, &sources, &s),
            [("handbrake_device", "pedals".into()), ("handbrake_button", "7".into())]
        );
    }

    #[test]
    fn the_device_is_written_as_its_name_or_its_ids() {
        let all = rest(0);
        let f = |i: usize| Found { dev: all[i].dev.clone(), wheel: all[i].wheel, control: Control::Button(1) };
        assert_eq!(device_text(&f(0), &all), "");
        assert_eq!(device_text(&f(1), &all), "Pedals");
        let mut twins = rest(0);
        twins.push(Source { dev: Dev { name: "Pedals".into(), ffb: false, vidpid: (0x30b7, 0x1001) }, ..twins[1].clone() });
        let t = Found { dev: twins[2].dev.clone(), wheel: false, control: Control::Button(1) };
        assert_eq!(device_text(&t, &twins), "VID_30B7&PID_1001");
    }

    #[test]
    fn assignments_and_clears_are_valid_ini() {
        let mut s = Settings::default();
        s.shifter = [13, 8, 9, 10, 11, 12, 14];
        let dev = Dev { name: "d".into(), ffb: false, vidpid: (1, 1) };
        let f = |control| Found { dev: dev.clone(), wheel: false, control };
        let ax = f(axis(Axis::Slider1, true));
        let b = f(Control::Button(7));
        assert_eq!(assign(Target::Gas, &ax, "Pedals", &s), [("pedals_device", "Pedals".to_owned()), ("gas", "Slider1-".to_owned())]);
        assert_eq!(assign(Target::Gear(2), &b, "", &s)[1], ("shifter", "13,8,7,10,11,12,14".to_owned()));
        assert_eq!(assign(Target::Gear(2), &b, "TH8A", &s)[1], ("shifter", "0,0,7,0,0,0,0".to_owned()), "a new device starts empty");
        assert!(assign(Target::Gas, &b, "", &s).is_empty());
        assert_eq!(clear(Target::Gear(0), &s), [("shifter", "0,8,9,10,11,12,14".to_owned())]);
        assert!(clear(Target::Steer, &s).is_empty());
        for t in TARGETS {
            for edits in [assign(t, &ax, "x", &s), assign(t, &b, "x", &s), clear(t, &s)] {
                for (k, v) in edits {
                    s.clone().set(k, &v).unwrap_or_else(|e| panic!("{k} = {v}: {e}"));
                }
            }
        }
    }

    #[test]
    fn rows_show_the_assignment_and_the_prompt() {
        let (s, w) = Settings::parse("device = MOZA R12\npedals_device = Heusinkveld Sprint\nbrake = Ry-\npaddle_up = 5");
        assert!(w.is_empty());
        let r = rows(&s, Lang::Fr, None);
        assert_eq!(r.len(), TARGETS.len());
        assert_eq!((r[0].label, r[0].value.as_str()), ("Direction", "X · MOZA R12"));
        assert_eq!(r[2].value, "Ry- · Heusinkveld Spri");
        assert_eq!(r[4].value, "-");
        assert_eq!(r[13].value, "bouton 5");
        let r = rows(&s, Lang::En, Some(Target::Brake));
        assert_eq!((r[2].value.as_str(), r[2].hint), ("...", "Pedals up, then press this one fully..."));
        assert_eq!(r[13].value, "button 5");
    }
}
