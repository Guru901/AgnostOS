//! Opt-in QEMU checks for the boot filesystem and cooperative tasks.

use core::fmt::{self, Write};
use x86_64::instructions::port::Port;

#[cfg(feature = "task-smoke")]
static FIRST_ID: spin::Once<crate::task::TaskId> = spin::Once::new();
#[cfg(feature = "task-smoke")]
static SECOND_ID: spin::Once<crate::task::TaskId> = spin::Once::new();

pub(crate) struct DebugConsole;

impl Write for DebugConsole {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // SAFETY: the smoke runner maps QEMU's debug console at 0xe9.
        unsafe {
            let mut port = Port::<u8>::new(0xe9);
            for byte in text.bytes() {
                port.write(byte);
            }
        }
        Ok(())
    }
}

fn marker(text: &str) {
    let _ = DebugConsole.write_str(text);
}

#[cfg(feature = "bootfs-smoke")]
pub(crate) fn bootfs() {
    for (label, command) in [
        ("LIST", "ls /docs"),
        ("CAT", "cat \"/docs/hello world.txt\""),
        ("STAT", "stat \"/docs/hello world.txt\""),
        ("MISSING", "cat /missing"),
    ] {
        marker("\nBEGIN ");
        marker(label);
        marker("\n");
        crate::commands::run_command(command);
        marker("\nEND ");
        marker(label);
        marker("\n");
    }
    marker("BOOTFS:PASS\n");
}

#[cfg(feature = "task-smoke")]
fn first() {
    let local = core::hint::black_box(41usize);
    // Accessing the scheduler while running must not deadlock.
    if crate::task::with_scheduler(|scheduler| scheduler.current()).is_none() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:A1\n");
    if crate::task::yield_now().is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    if local != 41 {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:A2\n");
    if crate::task::sleep_until(crate::timer::ticks().saturating_add(5)).is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:A3\n");
    if crate::task::block().is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:A4\n");
    let Some(second) = SECOND_ID.get() else {
        marker("TASK:FAIL\n");
        return;
    };
    if crate::task::join(*second).is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:A5\n");
}

#[cfg(feature = "task-smoke")]
fn second() {
    marker("TASK:B1\n");
    if crate::task::yield_now().is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:B2\n");
    if crate::task::sleep_until(crate::timer::ticks().saturating_add(15)).is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    let Some(first) = FIRST_ID.get() else {
        marker("TASK:FAIL\n");
        return;
    };
    let result = crate::task::with_scheduler(|scheduler| scheduler.wake(*first));
    if result.is_err() {
        marker("TASK:FAIL\n");
        return;
    }
    marker("TASK:B3\n");
    if crate::task::yield_now().is_err() {
        marker("TASK:FAIL\n");
    }
}

#[cfg(feature = "task-smoke")]
pub(crate) fn tasks() {
    use crate::task::{self, TaskState};
    let ids = task::with_scheduler(|scheduler| {
        Some((
            scheduler.spawn_stackful(first).ok()?,
            scheduler.spawn_stackful(second).ok()?,
        ))
    });
    let Some((first, second)) = ids else {
        marker("TASK:FAIL\n");
        return;
    };
    FIRST_ID.call_once(|| first);
    SECOND_ID.call_once(|| second);
    let deadline = crate::timer::ticks().saturating_add(2000);
    loop {
        if task::run_ready(crate::timer::ticks(), 1).is_err() {
            marker("TASK:FAIL\n");
            return;
        }
        let result = task::with_scheduler(|scheduler| {
            Some((
                scheduler.state(first),
                scheduler.state(second),
                scheduler.has_runnable(crate::timer::ticks()),
            ))
        });
        let Some((a, b, runnable)) = result else {
            marker("TASK:FAIL\n");
            return;
        };
        if a == Some(TaskState::Finished) && b == Some(TaskState::Finished) {
            let reaped = task::with_scheduler(|scheduler| {
                scheduler.reap(first).is_ok() && scheduler.reap(second).is_ok()
            });
            marker(if reaped { "TASK:PASS\n" } else { "TASK:FAIL\n" });
            return;
        }
        if crate::timer::ticks() >= deadline {
            marker("TASK:FAIL\n");
            return;
        }
        if !runnable {
            crate::platform::halt();
        }
    }
}
