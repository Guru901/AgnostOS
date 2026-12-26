//! Shell module — interactive command-line interface for AgnostOS.
//!
//! Provides an interrupt-driven input loop that reads keyboard events and
//! dispatches them to the appropriate console or command handler. Commands
//! are parsed into a name, optional flags (prefixed with `-`), and positional
//! arguments.

use core::sync::atomic::Ordering;

use alloc::string::String;

#[cfg(feature = "mouse")]
use crate::mouse;
use crate::{
    PROMPT,
    commands::run_command,
    console,
    keyboard::{self, KEYBOARD_DROPPED, KeyboardEvent},
    task::TaskAction,
    timer::ticks,
};

#[cfg(feature = "mouse")]
use crate::mouse::MOUSE_DROPPED;

#[cfg(feature = "mouse")]
use crate::graphics::PixelCoord;
use core::sync::atomic::AtomicUsize;

static TASK_ONE_COUNT: AtomicUsize = AtomicUsize::new(1);
static TASK_TWO_COUNT: AtomicUsize = AtomicUsize::new(1);

fn task_one() -> TaskAction {
    let shi = TASK_ONE_COUNT.fetch_add(1, Ordering::Relaxed);
    if shi >= 10 {
        return TaskAction::Exit;
    }
    kprintln!("Task 1 ran: #{shi}");
    TaskAction::Yield
}

fn task_two() -> TaskAction {
    let shi = TASK_TWO_COUNT.fetch_add(1, Ordering::Relaxed);
    if shi >= 10 {
        return TaskAction::Exit;
    }
    kprintln!("Task 2 ran: #{shi}");
    TaskAction::Yield
}

/// Initializes and runs the interactive shell. Never returns (`-> !`).
///
/// Clears the screen, prints the initial prompt, and enters an input loop that
/// reads keyboard events and dispatches them:
///
/// - Printable characters are echoed and appended to the current line buffer.
/// - Enter runs the current line as a command via [`run_command`].
/// - Backspace erases the last character both from the buffer and the screen.
/// - Ctrl+C cancels the current line.
/// - Ctrl+L clears the screen.
/// - Arrow up/down navigate command history.
/// - Ctrl+Plus/Minus zoom the font in/out.
pub fn init() -> ! {
    console::clear_background();

    crate::task::with_scheduler(|scheduler| {
        scheduler.spawn(task_one).unwrap();
        scheduler.spawn(task_two).unwrap();
        if let Err(error) = scheduler.run_ready(crate::timer::ticks(), 10) {
            kprintln!("{error}");
        }
    });

    let mut line = String::new();
    #[cfg(feature = "mouse")]
    let mut mouse_x: i32 = 0;
    #[cfg(feature = "mouse")]
    let mut mouse_y: i32 = 0;

    kprint!("{PROMPT}");
    console::draw_cursor();
    #[cfg(feature = "profiling")]
    crate::profiling::guest_ready();
    #[cfg(feature = "mouse")]
    crate::interrupts::enable_mouse();

    loop {
        #[cfg(feature = "mouse")]
        {
            if let Some(event) = mouse::poll() {
                use crate::{CURSOR_H, CURSOR_W};
                console::with_framebuffer(|fb| {
                    mouse::erase_mouse_cursor(fb);
                    mouse_x = (mouse_x + event.dx.get() as i32)
                        .clamp(0, fb.width() as i32 - CURSOR_W as i32);
                    mouse_y = (mouse_y + event.dy.get() as i32)
                        .clamp(0, fb.height() as i32 - CURSOR_H as i32);
                    mouse::draw_mouse_cursor(
                        fb,
                        PixelCoord::new(mouse_x as usize, mouse_y as usize),
                    );
                });
            }
        }

        let now = ticks();

        crate::task::with_scheduler(|scheduler| {
            if let Err(e) = scheduler.run_ready(now, crate::globals::task::TASK_BUDGET) {
                // just for now.. make it better later.
                kprintln!("{e}");
            }
        });

        if now.is_multiple_of(100) {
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

        if let Some(key) = keyboard::poll() {
            console::erase_cursor();

            match key {
                KeyboardEvent::Char(c) => match c {
                    '\n' => {
                        kprintln!();
                        run_command(&line);
                        line.clear();
                        kprint!("{PROMPT}");
                        console::reset_input_cursor();
                    }
                    '\u{8}' => {
                        // backspace — remove last char from buffer and erase from screen
                        console::backspace(&mut line);
                    }
                    c => {
                        console::insert_char(&mut line, c);
                    }
                },
                KeyboardEvent::CtrlC => {
                    kprintln!("^C");
                    line.clear();
                    kprint!("{PROMPT}");
                    console::reset_input_cursor();
                }
                KeyboardEvent::ZoomIn => console::zoom_in(&line),
                KeyboardEvent::ZoomOut => console::zoom_out(&line),
                KeyboardEvent::ArrowRight => console::arrow_right(),
                KeyboardEvent::ArrowLeft => console::arrow_left(),
                KeyboardEvent::ArrowUp => console::arrow_up(&mut line),
                KeyboardEvent::ArrowDown => console::arrow_down(&mut line),
                KeyboardEvent::CtrlL => {
                    console::reset();
                    line.clear();
                    kprint!("{PROMPT}");
                }

                KeyboardEvent::Tab => console::auto_complete(&mut line),
            }

            console::draw_cursor();
        }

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
                || crate::task::with_scheduler(|scheduler| scheduler.has_runnable(ticks()))
        });
        #[cfg(feature = "idle-smoke")]
        if _slept {
            crate::idle_smoke::woke(ticks() != now, !keyboard::keyboard_queue_is_empty());
        }
    }
}
