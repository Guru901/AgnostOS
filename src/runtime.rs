//! Kernel runtime loop.
//!
//! The runtime owns the relationship between scheduling, services, and CPU
//! idling. The shell is one service polled by this loop and does not control
//! task dispatch or the idle instruction.

use core::sync::atomic::Ordering;

use crate::keyboard::KEYBOARD_DROPPED;
use crate::{keyboard, shell::Shell, task, timer::ticks};

#[cfg(feature = "mouse")]
use crate::mouse;

#[cfg(feature = "mouse")]
use crate::mouse::MOUSE_DROPPED;

/// Runs kernel services forever after hardware initialization.
pub fn run() -> ! {
    let mut shell = Shell::new();

    loop {
        let now = ticks();

        if let Err(error) = task::run_ready(now, crate::globals::task::TASK_BUDGET) {
            kprintln!("{error}");
        }

        shell.poll_once();
        report_dropped_input(now);

        // Check pending work with interrupts disabled. The platform uses
        // `sti; hlt` to avoid missing an IRQ between the check and sleep.
        let _slept = crate::platform::idle_unless(|| {
            let mouse_pending = {
                #[cfg(feature = "mouse")]
                {
                    !mouse::mouse_queue_is_empty()
                }
                #[cfg(not(feature = "mouse"))]
                {
                    false
                }
            };
            !keyboard::keyboard_queue_is_empty()
                || mouse_pending
                || task::with_scheduler(|scheduler| scheduler.has_runnable(ticks()))
        });

        #[cfg(feature = "idle-smoke")]
        if _slept {
            crate::idle_smoke::woke(ticks() != now, !keyboard::keyboard_queue_is_empty());
        }
    }
}

fn report_dropped_input(now: u64) {
    if !now.is_multiple_of(100) {
        return;
    }

    let keyboard_dropped = KEYBOARD_DROPPED.swap(0, Ordering::Relaxed);
    if keyboard_dropped > 0 {
        kprintln!("Dropped {} keyboard inputs", keyboard_dropped);
    }

    #[cfg(feature = "mouse")]
    {
        let mouse_dropped = MOUSE_DROPPED.swap(0, Ordering::Relaxed);
        if mouse_dropped > 0 {
            kprintln!("Dropped {} mouse inputs", mouse_dropped);
        }
    }
}
