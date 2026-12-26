//! Target-specific CPU operations with safe host-test fallbacks.

/// Runs `operation` with interrupts disabled on the x86_64 kernel target.
/// Host tests have no hardware interrupts, so they simply run the operation.
#[inline]
pub(crate) fn without_interrupts<R>(operation: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "x86_64")]
    {
        x86_64::instructions::interrupts::without_interrupts(operation)
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        operation()
    }
}

/// Reports whether CPU interrupts are enabled on the kernel target.
#[inline]
pub(crate) fn interrupts_enabled() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        x86_64::instructions::interrupts::are_enabled()
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Halts the CPU on the kernel target; yields the processor in host builds.
#[inline]
pub(crate) fn halt() {
    #[cfg(target_arch = "x86_64")]
    {
        x86_64::instructions::hlt();
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        core::hint::spin_loop();
    }
}

/// Disables maskable interrupts on the kernel target.
#[inline]
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub(crate) fn disable_interrupts() {
    #[cfg(target_arch = "x86_64")]
    x86_64::instructions::interrupts::disable();
}

/// Atomically enables interrupts and sleeps until the next interrupt.
#[inline]
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub(crate) fn enable_and_hlt() {
    #[cfg(target_arch = "x86_64")]
    x86_64::instructions::interrupts::enable_and_hlt();
}

/// Sleeps until an interrupt when `has_work` reports no pending work.
///
/// The predicate runs with maskable interrupts disabled. On return interrupts
/// are enabled. Call only from the kernel's normal loop after IRQ setup.
#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]
pub(crate) fn idle_unless(has_work: impl FnOnce() -> bool) -> bool {
    disable_interrupts();
    if has_work() {
        enable_interrupts();
        false
    } else {
        enable_and_hlt();
        true
    }
}

/// Enables maskable interrupts on the kernel target.
#[inline]
pub(crate) fn enable_interrupts() {
    #[cfg(target_arch = "x86_64")]
    x86_64::instructions::interrupts::enable();
}

/// Writes a 32-bit value to an I/O port on x86_64. Host builds do nothing.
///
/// # Safety
///
/// `port` and `value` must be valid for the active device protocol.
#[inline]
pub(crate) unsafe fn write_port_u32(port: u16, value: u32) {
    #[cfg(target_arch = "x86_64")]
    {
        use x86_64::instructions::port::Port;

        let mut port = Port::<u32>::new(port);
        // SAFETY: upheld by this function's caller.
        unsafe { port.write(value) };
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (port, value);
    }
}
