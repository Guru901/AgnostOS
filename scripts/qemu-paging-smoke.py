#!/usr/bin/env python3
"""Verify kernel image write and execute permissions under QEMU."""

import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
QEMU = shutil.which("qemu-system-x86_64")
OVMF = ROOT / "bios" / "OVMF.4m.fd"
RUST_TOOLCHAIN = os.environ.get("RUST_TOOLCHAIN", "nightly-2026-08-01")


def fail(message):
    raise RuntimeError(message)


def run_probe(temporary, feature, marker):
    boot = temporary / feature / "esp" / "EFI" / "BOOT"
    boot.mkdir(parents=True)
    subprocess.run(
        [
            "cargo",
            f"+{RUST_TOOLCHAIN}",
            "build",
            "--release",
            "--target",
            "x86_64-unknown-uefi",
            "--features",
            f"uefi-bin,{feature}",
        ],
        cwd=ROOT,
        check=True,
    )
    shutil.copy2(
        ROOT / "target" / "x86_64-unknown-uefi" / "release" / "agnostos.efi",
        boot / "BOOTX64.EFI",
    )

    trace = temporary / f"{feature}.trace"
    process = subprocess.Popen(
        [
            QEMU,
            "-bios",
            str(OVMF),
            "-drive",
            f"format=raw,file=fat:rw:{temporary / feature / 'esp'}",
            "-display",
            "none",
            "-serial",
            "none",
            "-monitor",
            "none",
            "-chardev",
            f"file,id=pagingtrace,path={trace}",
            "-device",
            "isa-debugcon,iobase=0xe9,chardev=pagingtrace",
        ],
        cwd=ROOT,
    )
    try:
        expected = f"{marker}\n"
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            output = trace.read_text(errors="replace") if trace.exists() else ""
            if expected in output:
                return
            time.sleep(0.02)
        output = trace.read_text(errors="replace") if trace.exists() else ""
        if expected in output:
            return
        fail(f"{feature} did not reach its expected fault; trace was: {output}")
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def main():
    if not QEMU:
        fail("qemu-system-x86_64 is required for the QEMU paging smoke test")
    if not OVMF.is_file():
        fail(f"missing UEFI firmware: {OVMF}")

    with tempfile.TemporaryDirectory(prefix="agnostos-paging-smoke-") as temporary:
        temporary = Path(temporary)
        run_probe(temporary, "paging-smoke-write", "W")
        run_probe(temporary, "paging-smoke-execute", "X")
        print("QEMU paging smoke test passed")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(f"QEMU paging smoke test failed: {error}", file=sys.stderr)
        sys.exit(1)
