//! Shell module — interactive command-line interface for AgnostOS.
//!
//! Provides an interrupt-driven input loop that reads keyboard events and
//! dispatches them to the appropriate console or command handler. Commands
//! are parsed into a name, optional flags (prefixed with `-`), and positional
//! arguments.

use alloc::string::String;

#[cfg(feature = "mouse")]
use crate::mouse;
use crate::{
    PROMPT,
    commands::run_command,
    console,
    keyboard::{self, KeyboardEvent},
};

#[cfg(feature = "mouse")]
use crate::graphics::PixelCoord;

/// Interactive shell state owned by the kernel runtime.
pub struct Shell {
    line: String,
    #[cfg(feature = "mouse")]
    mouse_x: i32,
    #[cfg(feature = "mouse")]
    mouse_y: i32,
}

impl Shell {
    /// Initializes the shell display and input state.
    pub fn new() -> Self {
        console::clear_background();
        kprint!("{PROMPT}");
        console::draw_cursor();
        #[cfg(feature = "profiling")]
        crate::profiling::guest_ready();
        #[cfg(feature = "mouse")]
        crate::interrupts::enable_mouse();

        Self {
            line: String::new(),
            #[cfg(feature = "mouse")]
            mouse_x: 0,
            #[cfg(feature = "mouse")]
            mouse_y: 0,
        }
    }

    /// Processes one round of shell input. Scheduling and idling belong to the
    /// kernel runtime, so this method never dispatches tasks or halts the CPU.
    pub fn poll_once(&mut self) {
        #[cfg(feature = "mouse")]
        {
            if let Some(event) = mouse::poll() {
                use crate::{CURSOR_H, CURSOR_W};
                console::with_framebuffer(|fb| {
                    mouse::erase_mouse_cursor(fb);
                    self.mouse_x = (self.mouse_x + event.dx.get() as i32)
                        .clamp(0, fb.width() as i32 - CURSOR_W as i32);
                    self.mouse_y = (self.mouse_y + event.dy.get() as i32)
                        .clamp(0, fb.height() as i32 - CURSOR_H as i32);
                    mouse::draw_mouse_cursor(
                        fb,
                        PixelCoord::new(self.mouse_x as usize, self.mouse_y as usize),
                    );
                });
            }
        }

        if let Some(key) = keyboard::poll() {
            console::erase_cursor();

            match key {
                KeyboardEvent::Char(c) => match c {
                    '\n' => {
                        kprintln!();
                        run_command(&self.line);
                        self.line.clear();
                        kprint!("{PROMPT}");
                        console::reset_input_cursor();
                    }
                    '\u{8}' => {
                        // backspace — remove last char from buffer and erase from screen
                        console::backspace(&mut self.line);
                    }
                    c => {
                        console::insert_char(&mut self.line, c);
                    }
                },
                KeyboardEvent::CtrlC => {
                    kprintln!("^C");
                    self.line.clear();
                    kprint!("{PROMPT}");
                    console::reset_input_cursor();
                }
                KeyboardEvent::ZoomIn => console::zoom_in(&self.line),
                KeyboardEvent::ZoomOut => console::zoom_out(&self.line),
                KeyboardEvent::ArrowRight => console::arrow_right(),
                KeyboardEvent::ArrowLeft => console::arrow_left(),
                KeyboardEvent::ArrowUp => console::arrow_up(&mut self.line),
                KeyboardEvent::ArrowDown => console::arrow_down(&mut self.line),
                KeyboardEvent::CtrlL => {
                    console::reset();
                    self.line.clear();
                    kprint!("{PROMPT}");
                }

                KeyboardEvent::Tab => console::auto_complete(&mut self.line),
            }

            console::draw_cursor();
        }
    }
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}
