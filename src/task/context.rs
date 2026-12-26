//! x86_64 cooperative context switching.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TaskContext {
    pub stack_pointer: usize,
    pub rbx: usize,
    pub rbp: usize,
    pub r12: usize,
    pub r13: usize,
    pub r14: usize,
    pub r15: usize,
}

impl TaskContext {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stack_pointer: 0,
            rbx: 0,
            rbp: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
        }
    }
}

/// Switch using the SysV x86_64 ABI, including on UEFI.
///
/// # Safety
/// Both pointers must be valid and distinct. The destination must contain a
/// live stack pointer with a saved frame in the order restored below. The
/// caller must keep both stacks alive until the switch returns.
#[cfg(target_arch = "x86_64")]
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
#[unsafe(naked)]
pub unsafe extern "sysv64" fn switch(from: *mut TaskContext, to: *const TaskContext) {
    core::arch::naked_asm!(
        "push r15",
        "push r14",
        "push r13",
        "push r12",
        "push rbp",
        "push rbx",
        "mov [rdi], rsp",
        "mov rsp, [rsi]",
        "pop rbx",
        "pop rbp",
        "pop r12",
        "pop r13",
        "pop r14",
        "pop r15",
        "ret",
    );
}

#[cfg(test)]
mod tests {
    use super::TaskContext;

    #[test]
    fn context_layout_matches_switch() {
        assert_eq!(
            core::mem::size_of::<TaskContext>(),
            7 * core::mem::size_of::<usize>()
        );
        assert_eq!(core::mem::offset_of!(TaskContext, stack_pointer), 0);
    }
}
