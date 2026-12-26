//! Opt-in QEMU probes for kernel image write and execute protections.

use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use x86_64::structures::idt::PageFaultErrorCode;

const NONE: u8 = 0;
const WRITE_TEXT: u8 = 1;
const EXECUTE_DATA: u8 = 2;

static EXPECTED: AtomicU8 = AtomicU8::new(NONE);
static EXPECTED_ADDRESS: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "paging-smoke-execute")]
#[repr(align(4096))]
struct ExecutionProbe([u8; 2]);

#[cfg(feature = "paging-smoke-execute")]
static mut EXECUTION_PROBE: ExecutionProbe = ExecutionProbe([0x0f, 0x0b]); // `ud2` if NX is missing.

#[cfg(feature = "paging-smoke-write")]
#[inline(never)]
fn text_probe() {
    core::hint::spin_loop();
}

fn debug_marker(marker: u8) {
    // SAFETY: the smoke runner attaches QEMU's debug console to port 0xe9.
    unsafe {
        let mut port = x86_64::instructions::port::Port::new(0xe9);
        port.write(marker);
        port.write(b'\n');
    }
}

pub(crate) fn trigger() -> ! {
    #[cfg(feature = "paging-smoke-write")]
    {
        let target = text_probe as *const () as usize;
        EXPECTED_ADDRESS.store(target, Ordering::Relaxed);
        EXPECTED.store(WRITE_TEXT, Ordering::Release);
        // Read one byte, then write the same value back. A missing write
        // protection lets the probe continue and emits failure marker E.
        unsafe {
            core::arch::asm!(
                "mov al, byte ptr [{target}]",
                "mov byte ptr [{target}], al",
                target = in(reg) target,
                out("rax") _,
                options(nostack),
            );
        }
    }

    #[cfg(feature = "paging-smoke-execute")]
    {
        // SAFETY: the boot CPU alone accesses this probe in this opt-in build.
        let target = unsafe { core::ptr::addr_of_mut!(EXECUTION_PROBE.0) as usize };
        EXPECTED_ADDRESS.store(target, Ordering::Relaxed);
        EXPECTED.store(EXECUTE_DATA, Ordering::Release);
        // The probe contains `ud2`; if NX is missing, the invalid-opcode path
        // emits I instead of the expected execute-protection marker X.
        unsafe {
            core::arch::asm!(
                "jmp {target}",
                target = in(reg) target,
                options(nostack),
            );
        }
    }

    debug_marker(b'E');
    halt()
}

pub(crate) fn handle_page_fault(address: u64, error_code: PageFaultErrorCode) -> bool {
    let expected = EXPECTED.load(Ordering::Acquire);
    if address != EXPECTED_ADDRESS.load(Ordering::Relaxed) as u64
        || !error_code.contains(PageFaultErrorCode::PROTECTION_VIOLATION)
    {
        return false;
    }
    let valid = match expected {
        WRITE_TEXT => {
            error_code.contains(PageFaultErrorCode::CAUSED_BY_WRITE)
                && !error_code.contains(PageFaultErrorCode::INSTRUCTION_FETCH)
        }
        EXECUTE_DATA => error_code.contains(PageFaultErrorCode::INSTRUCTION_FETCH),
        _ => false,
    };
    if !valid {
        return false;
    }

    debug_marker(if expected == WRITE_TEXT { b'W' } else { b'X' });
    true
}

pub(crate) fn unexpected_exception() {
    debug_marker(b'I');
}

fn halt() -> ! {
    loop {
        x86_64::instructions::hlt();
    }
}
