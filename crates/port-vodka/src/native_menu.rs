//! Versioned bridge to the VODKA overlay. Only the wheel worker interacts with the menu or devices.

use std::fmt::Write;
use std::sync::{
    RwLock,
    atomic::{AtomicU32, AtomicU64, Ordering},
};

use wheel_core::menu::{Nav, Page};

use crate::overlay::Frame;

/// Odd epochs are open. Reopening starts a new epoch so the host cannot receive an old frame.
static SESSION: AtomicU32 = AtomicU32::new(0);
static INPUT: AtomicU64 = AtomicU64::new(0);
static GENERATION: AtomicU32 = AtomicU32::new(0);
static SNAPSHOT: RwLock<Option<(u32, String)>> = RwLock::new(None);

const NAV_FLAGS: u32 = 127;

pub(crate) fn session() -> u32 {
    SESSION.load(Ordering::Acquire)
}

fn set_active(active: bool) {
    let _ = SESSION.try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
        ((s & 1 != 0) != active).then(|| s.wrapping_add(1))
    });
}

fn enqueue(value: u32) {
    let s = session();
    if s & 1 == 0 {
        return;
    }
    let next = u64::from(s) << 32;
    let _ = INPUT.try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
        (session() == s).then(|| {
            let flags = if old >> 32 == u64::from(s) { old as u32 } else { 0 };
            next | u64::from(flags | (value & NAV_FLAGS))
        })
    });
}

pub(crate) fn take_flags(s: u32) -> u32 {
    INPUT.try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
        (v >> 32 == u64::from(s)).then_some(0)
    }).map_or(0, |v| v as u32)
}

pub(crate) fn nav(flags: u32, page: Page, waiting: bool) -> Nav {
    Nav {
        up: flags & 1 != 0,
        down: flags & 2 != 0,
        left: flags & 4 != 0 || (page == Page::Bind && !waiting && flags & 64 != 0),
        right: flags & 8 != 0,
        accept: flags & 16 != 0,
        back: page != Page::Root && flags & 32 != 0,
        erase: (page == Page::Search || waiting) && flags & 64 != 0,
        ..Default::default()
    }
}

fn field(out: &mut String, text: &str) {
    out.extend(text.chars().map(|c| if c.is_control() { ' ' } else { c }));
}

fn encode(frame: &Frame, root: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}\t{}", frame.selected, u8::from(root));
    field(&mut out, &frame.heading);
    out.push('\n');
    field(&mut out, &frame.footer);
    out.push('\n');
    for row in &frame.rows {
        field(&mut out, row.label);
        out.push('\t');
        field(&mut out, &row.value);
        out.push('\t');
        field(&mut out, row.hint);
        out.push('\n');
    }
    out
}

pub(crate) fn publish(s: u32, frame: &Frame, root: bool) {
    let text = encode(frame, root);
    let Ok(mut snapshot) = SNAPSHOT.write() else { return };
    if snapshot.as_ref().is_none_or(|(epoch, old)| *epoch != s || *old != text) {
        *snapshot = Some((s, text));
        // Reserve 0 for the absence of a snapshot.
        let _ = GENERATION.try_update(Ordering::Release, Ordering::Relaxed, |v| {
            Some(v.wrapping_add(1).max(1))
        });
    }
}

/// Commands: 0 copies a complete UTF-8 frame, 1 enters the tab, 2 leaves the tab,
/// 3 queues navigation flags, 4 reads the current frame generation.
///
/// # Safety
/// For command 0 a non-null `out` must point at `cap` writable bytes, exclusively
/// borrowed for the call. Other commands ignore both buffer arguments.
#[no_mangle]
pub unsafe extern "system" fn gta6_wheel_settings_v1(cmd: u32, value: u32, out: *mut u8, cap: u32) -> u32 {
    match cmd {
        0 | 4 => {
            let s = session();
            let Ok(snapshot) = SNAPSHOT.try_read() else { return 0 };
            let Some((epoch, text)) = snapshot.as_ref() else { return 0 };
            if s & 1 == 0 || *epoch != s || session() != s {
                return 0;
            }
            if cmd == 4 {
                return GENERATION.load(Ordering::Acquire);
            }
            let len = text.len();
            if out.is_null() || len > cap as usize {
                return 0;
            }
            // SAFETY: checked the length and non-null pointer, whose remaining validity is the caller's contract.
            unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, len) };
            len as u32
        }
        1 => { set_active(true); 1 }
        2 => { set_active(false); 1 }
        3 => { enqueue(value); 1 }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wheel_core::menu::{Group, Lang, Row, Tone};

    #[test]
    fn frames_keep_three_header_lines_and_sanitize_field_separators() {
        let frame = Frame {
            lang: Lang::En,
            selected: 2,
            heading: "Wheel\nmenu".into(),
            footer: "Arrows\tmove".into(),
            rows: vec![Row {
                sub: None,
                label: "First\tgear",
                value: "Dépôt\r\nUSB".into(),
                hint: "Set\0input",
                tone: Tone::Plain,
            }],
        };
        assert_eq!(encode(&frame, true), "2\t1\nWheel menu\nArrows move\nFirst gear\tDépôt  USB\tSet input\n");
    }

    #[test]
    fn native_back_leaves_pages_but_host_owns_the_root() {
        assert!(!nav(32, Page::Root, false).back);
        assert!(nav(32, Page::Category(Group::Ffb), false).back);
        assert!(nav(64, Page::Bind, false).left);
        assert!(nav(64, Page::Bind, true).erase);
        assert!(!nav(64, Page::Category(Group::Ffb), false).back);
    }

    #[test]
    fn abi_waits_for_a_frame_never_truncates_it_and_discards_old_sessions() {
        let frame = Frame {
            lang: Lang::En,
            selected: 0,
            heading: "Wheel settings".into(),
            footer: String::new(),
            rows: Vec::new(),
        };
        // SAFETY: the test buffer is exclusively owned and its actual length is passed to the ABI.
        let mut copy = [0; 128];
        let mut call = |cmd, value, cap| unsafe { gta6_wheel_settings_v1(cmd, value, copy.as_mut_ptr(), cap) };
        assert_eq!(call(1, 0, 0), 1);
        let first = session();
        assert_eq!(call(4, 0, 0), 0);
        assert_eq!(call(3, 0x82, 0), 1);
        assert_eq!(take_flags(first), 2);
        publish(first, &frame, true);
        let generation = call(4, 0, 0);
        assert_ne!(generation, 0);
        assert_eq!(call(0, 0, 3), 0);
        let size = call(0, 0, 128) as usize;
        assert_eq!(&copy[..size], encode(&frame, true).as_bytes());
        publish(first, &frame, true);
        // SAFETY: the non-copy commands ignore pointer and capacity.
        let cmd = |code| unsafe { gta6_wheel_settings_v1(code, 0, std::ptr::null_mut(), 0) };
        assert_eq!(cmd(4), generation);
        assert_eq!(cmd(2), 1);
        assert_eq!(cmd(4), 0);
        assert_eq!(cmd(1), 1);
        assert_eq!(cmd(4), 0);
        assert_eq!(cmd(2), 1);
    }
}
