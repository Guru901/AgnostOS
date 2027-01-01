//! Heap-backed stacks whose addresses remain stable while tasks are suspended.

use crate::globals::task::{STACK_FRAME_WORDS, TASK_STACK_SIZE};
use alloc::{boxed::Box, vec::Vec};
use core::cell::UnsafeCell;

pub struct TaskStack {
    bytes: Box<[UnsafeCell<u8>]>,
}

impl TaskStack {
    #[must_use]
    pub fn new() -> Self {
        Self {
            bytes: (0..TASK_STACK_SIZE)
                .map(|_| UnsafeCell::new(0))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }

    #[must_use]
    pub fn top(&self) -> usize {
        (UnsafeCell::raw_get(self.bytes.as_ptr()) as usize + self.bytes.len()) & !15
    }

    /// Build the initial frame with SysV function-entry stack alignment.
    pub fn initialize_frame(&mut self, context: &super::context::TaskContext) -> usize {
        let end = UnsafeCell::raw_get(self.bytes.as_ptr()) as usize + self.bytes.len();
        let stack_pointer = (end & !15) - (STACK_FRAME_WORDS + 1) * core::mem::size_of::<usize>();
        let frame = [
            context.rbx,
            context.rbp,
            context.r12,
            context.r13,
            context.r14,
            context.r15,
            super::task_trampoline as *const () as usize,
        ];
        // SAFETY: the aligned frame fits in the owned stack. The extra word
        // above it gives the trampoline the ABI's required entry alignment.
        unsafe {
            core::ptr::copy_nonoverlapping(
                frame.as_ptr(),
                stack_pointer as *mut usize,
                STACK_FRAME_WORDS,
            );
        }
        stack_pointer
    }
}

impl Default for TaskStack {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::TaskStack;

    #[test]
    fn stack_and_initial_frame_are_aligned() {
        let mut stack = TaskStack::new();
        let frame = stack.initialize_frame(&super::super::context::TaskContext::new());
        assert_eq!(stack.top() % 16, 0);
        assert_eq!((frame + super::STACK_FRAME_WORDS * 8) % 16, 8);
    }
}
