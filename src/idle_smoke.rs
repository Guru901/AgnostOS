//! QEMU markers for returns from the shell's idle instruction.

use core::sync::atomic::{AtomicBool, Ordering};

static TIMER_REPORTED: AtomicBool = AtomicBool::new(false);
static KEY_REPORTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn woke(timer: bool, keyboard: bool) {
    if timer && !keyboard && !TIMER_REPORTED.swap(true, Ordering::Relaxed) {
        marker(b'T');
    }
    if keyboard && !KEY_REPORTED.swap(true, Ordering::Relaxed) {
        marker(b'K');
    }
}

fn marker(kind: u8) {
    // SAFETY: the opt-in QEMU runner attaches a debug console at 0xe9.
    unsafe {
        let mut port = x86_64::instructions::port::Port::new(0xe9);
        port.write(b'Z');
        port.write(kind);
        port.write(b'\n');
    }
}
