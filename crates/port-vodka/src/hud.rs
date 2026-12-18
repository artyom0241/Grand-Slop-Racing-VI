//! Layered, click-through windows for the driving HUD and the compact input display.
//! Both windows share an overlay thread. The wheel worker only publishes frames.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, PoisonError, TryLockError};

use game_gta6_xbox_1021 as game;
use wheel_core::devices::{self, Extra};
use wheel_core::hud::{gear_text, Hud, HudFrame, HudIn, InputFrame, InputPlacement, ShiftCue, EVERY_MS};
use wheel_core::log;
use wheel_core::settings::Settings;
use wheel_core::types::{CarState, Effects, GearMode, RawWheel, WheelInput};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, DrawTextW, GdiFlush, GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA,
    AC_SRC_OVER, BLENDFUNCTION, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HFONT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetMessageW, PostMessageW,
    RegisterClassExW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST,
    MA_NOACTIVATE, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP,
    WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::overlay::{client_rect, font, wide, Canvas, Surface};

pub const CLASS: &str = "gta6_wheel_hud";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Frames {
    driving: Option<HudFrame>,
    inputs: Option<InputFrame>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Panel {
    Driving(HudFrame),
    Inputs(InputFrame),
}

struct Shared {
    game: usize,
    frames: Frames,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { game: 0, frames: Frames { driving: None, inputs: None } });
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);

const WM_SYNC: u32 = WM_APP + 1;

/// Hands the window what to draw, without waiting; false: the window's thread holds the lock, try again.
fn set(game: usize, frames: &Frames) -> bool {
    {
        let mut s = match SHARED.try_lock() {
            Ok(s) => s,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return false,
        };
        s.game = game;
        s.frames = frames.clone();
    }
    let w = WINDOW.load(SeqCst);
    if w != 0 {
        // SAFETY: posting to our own window (a stale handle only makes the call fail).
        unsafe { PostMessageW(w as HWND, WM_SYNC, 0, 0) };
    }
    true
}

fn start() {
    if STARTED.swap(true, SeqCst) {
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("gta6_wheel hud".into()).spawn(run) {
        log::line(format!("hud: overlay thread not started ({e}); the HUD is off"));
        FAILED.store(true, SeqCst);
    }
}

/// The HUD on the runtime thread.
#[derive(Default)]
pub struct HudRt {
    model: Hud,
    next_ms: u64,
    last_shift: Option<(u64, ShiftCue)>,
    /// What the window was last given (`None`: nothing yet).
    sent: Option<(usize, Frames)>,
}

pub struct Inputs<'a> {
    pub mapped: &'a WheelInput,
    pub raw: &'a RawWheel,
    pub extra: &'a Extra,
    pub handbrake_engaged: bool,
    pub mode: GearMode,
}

/// What the HUD reads this tick.
pub struct Tick<'a> {
    pub now_ms: u64,
    pub game: Option<HWND>,
    /// Driving a car, game window focused, menu closed.
    pub driving: bool,
    pub user: &'a Settings,
    pub input: Option<&'a WheelInput>,
    pub controls: Option<Inputs<'a>>,
    pub car: Option<&'a CarState>,
    pub effects: Option<Effects>,
}

impl HudRt {
    /// Display a sampled sequential edge long enough to remain visible between HUD frames.
    pub fn shift(&mut self, now_ms: u64, step: i32) {
        let direction = if step > 0 { ShiftCue::Up } else { ShiftCue::Down };
        self.last_shift = Some((now_ms, direction));
    }

    pub fn tick(&mut self, t: &Tick) {
        // Never turned on: nothing is read, started or sent.
        if (!t.user.hud && !t.user.input_hud && self.sent.is_none()) || FAILED.load(SeqCst) {
            return;
        }
        let game = t.game.map_or(0, |h| h as usize);
        let visible = t.driving && game::game_in_play();
        let driving = visible && t.user.hud;
        let controls = t.controls.as_ref().filter(|_| visible && t.user.input_hud);
        if driving || controls.is_some() {
            if t.now_ms < self.next_ms {
                return;
            }
            self.next_ms = t.now_ms + EVERY_MS;
            start();
        }
        let driving = if driving {
            let motion = game::vehicle_motion();
            let i = t.input;
            let steer = i.map_or(0.0, |i| i.steer);
            Some(self.model.update(
                &HudIn {
                    now_ms: t.now_ms,
                    gear: t.car.map(|c| c.gear),
                    speed_kmh: motion.map(|m| m.0),
                    accel_kmh_s: motion.map_or(0.0, |m| m.1),
                    forward: game::car_frame().map(|m| m[1]),
                    rpm: t.car.map_or(0.0, |c| c.rpm),
                    top_rpm: t.car.map_or(0.0, |c| c.top_rpm),
                    gas: i.map_or(0.0, |i| i.gas),
                    brake: i.map_or(0.0, |i| i.brake),
                    clutch: i.map_or(0.0, |i| i.clutch),
                    wheel_pos: if t.user.axis_steer.invert { -steer } else { steer },
                    effects: t.effects,
                },
                t.user.hud_mph,
            ))
        } else {
            self.model.reset();
            None
        };
        let inputs = controls.map(|input| {
            let lever = t.user.shifter.iter().any(|&n| n != 0).then(|| {
                let buttons = if t.user.shifter_device.trim().is_empty() {
                    Some(input.mapped.buttons)
                } else {
                    input.extra.shifter.map(|read| read.buttons)
                };
                buttons.map(|buttons| wheel_core::shifter::lever_position(buttons, &t.user.shifter))
            }).flatten();
            let shift = if input.mode == GearMode::HPattern {
                lever.map(ShiftCue::Lever)
            } else {
                self.last_shift.filter(|(at, _)| t.now_ms.saturating_sub(*at) < 260).map(|(_, cue)| cue)
                    .or_else(|| lever.filter(|&gear| gear != 0).map(ShiftCue::Lever))
            };
            let (travel, button) = devices::handbrake_input(input.raw, input.extra, t.user);
            InputFrame::read(
                input.mapped,
                wheel_core::shaping::wheel_deg(input.mapped, t.user),
                if button { 1.0 } else { travel },
                input.handbrake_engaged,
                t.car.map(|car| car.gear),
                shift,
                InputPlacement { x: t.user.input_hud_x, y: t.user.input_hud_y, scale: t.user.input_hud_scale },
            )
        });
        if !visible {
            self.last_shift = None;
        }
        let now = (game, Frames { driving, inputs });
        if self.sent.as_ref() != Some(&now) && set(now.0, &now.1) {
            self.sent = Some(now);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    // SAFETY: the arguments as Windows gave them.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn create(title: &str, register: bool) -> Result<HWND, String> {
    let class = wide(CLASS);
    let title = wide(title);
    // SAFETY: a null name gives the exe module; the class and window are ours, their strings outlive the calls.
    unsafe {
        let hinst = GetModuleHandleW(core::ptr::null());
        let mut wc: WNDCLASSEXW = core::mem::zeroed();
        wc.cbSize = core::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        if register && RegisterClassExW(&wc) == 0 {
            return Err(format!("RegisterClassExW error {}", GetLastError()));
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            hinst,
            core::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(format!("CreateWindowExW error {}", GetLastError()));
        }
        Ok(hwnd)
    }
}

fn run() {
    let window = |title, register| {
        create(title, register).unwrap_or_else(|e| {
            log::line(format!("hud: {title} window not created ({e})"));
            core::ptr::null_mut()
        })
    };
    let driving = window("gta6_wheel hud", true);
    let inputs = window("gta6_wheel inputs", false);
    let hwnd = if driving.is_null() { inputs } else { driving };
    if hwnd.is_null() {
        FAILED.store(true, SeqCst);
        return;
    }
    WINDOW.store(hwnd as usize, SeqCst);
    log::line("hud: overlay window ready");
    let mut hud_painter = Painter::default();
    let mut inputs_painter = Painter::default();
    let mut sync = || {
        let (game, frames) = {
            let s = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            (s.game, s.frames.clone())
        };
        // SAFETY: plain query.
        let foreground = game != 0 && unsafe { GetForegroundWindow() } as usize == game;
        let rect = foreground.then(|| client_rect(game as HWND)).flatten();
        hud_painter.sync(driving, rect, frames.driving.map(Panel::Driving));
        inputs_painter.sync(inputs, rect, frames.inputs.map(Panel::Inputs));
    };
    // SAFETY: our window, on its own thread.
    unsafe { SetTimer(hwnd, 1, 250, None) };
    sync();
    // SAFETY: a plain message loop on this thread; `msg` is a valid MSG.
    unsafe {
        let mut msg: MSG = core::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0);
            if r == 0 || r == -1 {
                break;
            }
            if msg.hwnd == hwnd && (msg.message == WM_SYNC || msg.message == WM_TIMER) {
                sync();
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

const BG: u32 = 0x101418;
const WHITE: u32 = 0xF2F5F7;
const GREY: u32 = 0x8C98A4;
const PINK: u32 = 0xFF2E88;
const TEAL: u32 = 0x2EE6D6;
const BLUE: u32 = 0x4C8DFF;
const RED: u32 = 0xFF3030;
const AMBER: u32 = 0xFFB44A;

#[derive(Default)]
struct Painter {
    visible: bool,
    shown: Option<((i32, i32, i32, i32), Panel)>,
    surface: Option<Surface>,
    scratch: Option<Surface>,
    /// The scale (thousandths) the fonts were made for; gear, speed, small.
    fonts: Option<(i32, [HFONT; 3])>,
    failures: u32,
}

impl Painter {
    fn sync(&mut self, hwnd: HWND, rect: Option<(i32, i32, i32, i32)>, frame: Option<Panel>) {
        if hwnd.is_null() {
            return;
        }
        if self.failures >= 5 {
            self.hide(hwnd);
            return;
        }
        let (Some(f), Some(r)) = (frame, rect) else {
            self.hide(hwnd);
            return;
        };
        if self.visible && self.shown.as_ref().is_some_and(|(sr, sf)| *sr == r && *sf == f) {
            return;
        }
        let painted = match &f {
            Panel::Driving(f) => self.paint(hwnd, r, f),
            Panel::Inputs(f) => self.paint_inputs(hwnd, r, f),
        };
        if painted {
            self.failures = 0;
            self.shown = Some((r, f));
            if !self.visible {
                self.visible = true;
                // SAFETY: our window; shown without activation, kept on top.
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        } else {
            // SAFETY: plain query.
            let err = unsafe { GetLastError() };
            self.hide(hwnd);
            self.failures += 1;
            if self.failures == 5 {
                log::line(format!("hud: panel disabled after 5 drawing errors (GDI error {err})"));
            }
        }
    }

    fn hide(&mut self, hwnd: HWND) {
        if self.visible {
            self.visible = false;
            self.shown = None;
            // SAFETY: our window.
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    /// One line of text in `rgb`, centred in the box (x, y, w, h).
    fn text(&mut self, s: &str, font: HFONT, rgb: u32, (x, y, w, h): (i32, i32, i32, i32)) {
        let (Some(sc), Some(main)) = (self.scratch.as_mut(), self.surface.as_mut()) else { return };
        let (w, h) = (w.min(sc.w), h.min(sc.h));
        if w <= 0 || h <= 0 {
            return;
        }
        let sw = sc.w;
        // SAFETY: flush GDI's pending drawing before touching the pixels.
        unsafe { GdiFlush() };
        sc.pixels().fill(0);
        // An empty string's buffer is a dangling pointer (0x2), which DrawTextW reads.
        if s.is_empty() {
            return;
        }
        let mut buf: Vec<u16> = s.encode_utf16().collect();
        let mut rc = RECT { left: 0, top: 0, right: w, bottom: h };
        // SAFETY: our DC, font and buffers, valid for the calls.
        unsafe {
            SelectObject(sc.dc, font);
            SetTextColor(sc.dc, 0x00FF_FFFF);
            SetBkMode(sc.dc, TRANSPARENT as _);
            DrawTextW(
                sc.dc,
                buf.as_mut_ptr(),
                buf.len() as i32,
                &mut rc,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            GdiFlush();
        }
        let (mw, mh) = (main.w, main.h);
        let mask: &[u32] = sc.pixels();
        let mut canvas = Canvas { px: main.pixels(), w: mw, h: mh };
        canvas.coverage(mask, sw, w, h, x, y, rgb);
    }

    fn fonts(&mut self, k: f32) -> [HFONT; 3] {
        let scale = (k * 1000.0) as i32;
        if let Some((s, f)) = self.fonts {
            if s == scale {
                return f;
            }
            // None of the old fonts stays selected in the scratch DC when they are deleted.
            if let Some(sc) = self.scratch.as_ref() {
                sc.restore_font();
            }
            for old in f {
                // SAFETY: our own font, selected nowhere now.
                unsafe { DeleteObject(old) };
            }
        }
        let px = |v: f32| (v * k).round() as i32;
        let f = [font(px(86.0), 700), font(px(42.0), 600), font(px(13.0), 600)];
        self.fonts = Some((scale, f));
        f
    }

    fn prepare(&mut self, w: i32, h: i32, text_height: i32) -> bool {
        if self.surface.as_ref().is_none_or(|sf| sf.w != w || sf.h != h) {
            self.surface = None;
            self.surface = Surface::new(w, h);
        }
        let (sw, sh) = (w, text_height.max(1));
        if self.scratch.as_ref().is_none_or(|sc| sc.w != sw || sc.h != sh) {
            self.scratch = None;
            self.scratch = Surface::new(sw, sh);
        }
        self.surface.is_some() && self.scratch.is_some()
    }

    fn paint(&mut self, hwnd: HWND, (x, y, cw, ch): (i32, i32, i32, i32), f: &HudFrame) -> bool {
        let k = (ch as f32 / 1080.0).clamp(0.5, 4.0);
        let s = |v: f32| (v * k).round() as i32;
        let (w, h) = (s(380.0).min(cw).max(1), s(206.0).min(ch).max(1));
        let margin = s(32.0);
        let (ox, oy) = ((cw - w - margin).max(0), (ch - h - margin).max(0));
        if !self.prepare(w, h, s(110.0)) {
            return false;
        }
        let [f_gear, f_speed, f_small] = self.fonts(k);
        // SAFETY: flush before writing the pixels.
        unsafe { GdiFlush() };
        if let Some(sf) = self.surface.as_mut() {
            sf.pixels().fill(0);
            let mut c = Canvas { px: sf.pixels(), w, h };
            c.round_rect(0, 0, w, h, s(14.0) as f32, BG, 190);

            // Revs, with the shift light at the end.
            let bar_w = s(312.0);
            let fill = bar_w * i32::from(f.revs) / 100;
            c.round_rect(s(18.0), s(16.0), bar_w, s(12.0), s(6.0) as f32, 0xFFFFFF, 26);
            if fill > 0 {
                c.round_rect(s(18.0), s(16.0), fill, s(12.0), s(6.0) as f32, if f.shift { PINK } else { TEAL }, 255);
            }
            let (lrgb, la) = if f.shift { (RED, 255) } else { (0xFFFFFF, 26) };
            c.round_rect(s(342.0), s(11.0), s(22.0), s(22.0), s(11.0) as f32, lrgb, la);

            // Pedals: clutch, brake, throttle, filling upward.
            let (top, ph) = (s(44.0), s(108.0));
            for (i, (&v, rgb)) in f.pedals.iter().zip([BLUE, PINK, TEAL]).enumerate() {
                let px = s(152.0 + 20.0 * i as f32);
                c.round_rect(px, top, s(14.0), ph, s(5.0) as f32, 0xFFFFFF, 26);
                let fh = ph * i32::from(v) / 100;
                if fh > 0 {
                    c.round_rect(px, top + ph - fh, s(14.0), fh, s(5.0) as f32, rgb, 255);
                }
            }

            // G-meter: a disc, a ring at half scale, the dot.
            let (cx, cy, r) = (s(294.0), s(98.0), s(54.0));
            c.round_rect(cx - r, cy - r, 2 * r, 2 * r, r as f32, 0xFFFFFF, 22);
            c.round_rect(cx - r / 2, cy - r / 2, r / 2 * 2, r / 2 * 2, (r / 2) as f32, 0xFFFFFF, 18);
            c.round_rect(cx - r, cy, 2 * r, s(1.0).max(1), 0.0, 0xFFFFFF, 30);
            c.round_rect(cx, cy - r, s(1.0).max(1), 2 * r, 0.0, 0xFFFFFF, 30);
            let (gx, gy) = (f32::from(f.g.0) / 100.0, -f32::from(f.g.1) / 100.0);
            let n = (gx * gx + gy * gy).sqrt().max(1.0);
            let d = s(14.0);
            let dx = cx + (gx / n * r as f32).round() as i32;
            let dy = cy + (gy / n * r as f32).round() as i32;
            c.round_rect(dx - d / 2, dy - d / 2, d, d, d as f32 / 2.0, PINK, 255);

            // Force feedback output; red while it clips.
            if let Some((v, clip)) = f.ffb {
                let fill = bar_w * i32::from(v) / 100;
                let (bx, by) = (s(50.0), s(176.0));
                let (rgb, a) = if clip { (RED, 90) } else { (0xFFFFFF, 26) };
                c.round_rect(bx, by, bar_w, s(10.0), s(5.0) as f32, rgb, a);
                if fill > 0 {
                    c.round_rect(bx, by, fill, s(10.0), s(5.0) as f32, if clip { RED } else { WHITE }, 230);
                }
            }
        }
        self.text(&f.gear, f_gear, if f.shift { PINK } else { WHITE }, (s(12.0), s(34.0), s(128.0), s(88.0)));
        self.text(&f.speed, f_speed, WHITE, (s(12.0), s(116.0), s(128.0), s(44.0)));
        self.text(f.unit, f_small, GREY, (s(12.0), s(154.0), s(128.0), s(18.0)));
        if let Some((_, clip)) = f.ffb {
            self.text("FFB", f_small, if clip { RED } else { GREY }, (s(14.0), s(171.0), s(34.0), s(20.0)));
        }

        self.present(hwnd, x + ox, y + oy)
    }

    fn paint_inputs(&mut self, hwnd: HWND, (x, y, cw, ch): (i32, i32, i32, i32), f: &InputFrame) -> bool {
        let (k, ox, oy, w, h) = f.placement.layout(cw, ch);
        let s = |v: f32| (v * k).round() as i32;
        if !self.prepare(w, h, s(48.0)) {
            return false;
        }
        let [_, large, small] = self.fonts(k);
        let labels = ["CL", "BR", "TH", "HB"];
        let colors = [BLUE, RED, TEAL, AMBER];
        // SAFETY: flush pending GDI work before changing the DIB pixels.
        unsafe { GdiFlush() };
        if let Some(sf) = self.surface.as_mut() {
            sf.pixels().fill(0);
            let mut c = Canvas { px: sf.pixels(), w, h };
            c.round_rect(0, 0, w, h, 10.0 * k, BG, 224);
            c.round_rect(s(64.0), s(13.0), s(1.0).max(1), s(57.0), 0.0, WHITE, 35);
            for (i, (&level, rgb)) in f.travel.iter().zip(colors).enumerate() {
                let bx = s(76.0 + 24.0 * i as f32);
                let (top, bw, bh) = (s(13.0), s(14.0).max(1), s(49.0));
                c.round_rect(bx, top, bw, bh, 3.0 * k, if i == 3 { AMBER } else { WHITE }, 31);
                let fill = (bh * i32::from(level) + 50) / 100;
                c.round_rect(bx, top + bh - fill, bw, fill, 3.0 * k, rgb, 255);
            }

            let centre = (205.0 * k, 36.0 * k);
            let radius = 23.0 * k;
            let wheel = |c: &mut Canvas<'_>, r: f32, rgb| {
                let diameter = (2.0 * r).round() as i32;
                c.round_rect(
                    (centre.0 - r).round() as i32, (centre.1 - r).round() as i32, diameter, diameter, r, rgb, 255,
                );
            };
            wheel(&mut c, radius, 0xCAD6DF);
            wheel(&mut c, radius - 2.3 * k, BG);
            let rotation = f32::from(f.wheel_deg).to_radians();
            let point = |angle: f32, r: f32| (centre.0 + angle.sin() * r, centre.1 - angle.cos() * r);
            for offset in [1.45_f32, -1.45, std::f32::consts::PI] {
                c.stroke(centre, point(rotation + offset, radius - 1.5 * k), 2.6 * k, 0xCAD6DF);
            }
            wheel(&mut c, 4.0 * k, 0xCAD6DF);
            c.stroke(point(rotation, radius - 5.0 * k), point(rotation, radius + 0.5 * k), 3.6 * k, TEAL);
        }
        self.text(&gear_text(f.gear), large, WHITE, (s(9.0), s(9.0), s(46.0), s(48.0)));
        if let Some(cue) = f.shift {
            let text = match cue {
                ShiftCue::Up => "SHIFT ↑".to_owned(),
                ShiftCue::Down => "SHIFT ↓".to_owned(),
                ShiftCue::Lever(gear) => format!("H {}", gear_text(Some(gear))),
            };
            self.text(&text, small, TEAL, (s(5.0), s(60.0), s(54.0), s(16.0)));
        }
        for (i, label) in labels.iter().enumerate() {
            let color = if i == 3 && f.handbrake_engaged { AMBER } else { GREY };
            self.text(label, small, color, (s(73.0 + i as f32 * 24.0), s(64.0), s(20.0), s(15.0)));
        }
        self.text(&format!("{}°", f.wheel_deg), small, WHITE, (s(175.0), s(64.0), s(60.0), s(15.0)));
        self.present(hwnd, x + ox, y + oy)
    }

    fn present(&self, hwnd: HWND, x: i32, y: i32) -> bool {
        let Some(sf) = self.surface.as_ref() else { return false };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dst = POINT { x, y };
        let size = SIZE { cx: sf.w, cy: sf.h };
        let src = POINT { x: 0, y: 0 };
        // SAFETY: our window and surface; every pointer valid for the call.
        unsafe {
            GdiFlush();
            let screen = GetDC(core::ptr::null_mut());
            let ok = UpdateLayeredWindow(hwnd, screen, &dst, &size, sf.dc, &src, 0, &blend, ULW_ALPHA) != 0;
            ReleaseDC(core::ptr::null_mut(), screen);
            ok
        }
    }
}
