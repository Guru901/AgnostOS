#!/usr/bin/env python3
"""Check bootfs commands and stackful task lifecycle in a headless guest."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent


def check_trace(trace):
    for label, expected in [
        ("LIST", "hello world.txt"),
        ("CAT", "Hello from the boot filesystem."),
        ("STAT", "type: file"),
        ("MISSING", "not found"),
    ]:
        start = f"BEGIN {label}\n"
        end = f"END {label}"
        if start not in trace or end not in trace:
            return False
        section = trace.split(start, 1)[1].split(end, 1)[0]
        if expected not in section:
            raise RuntimeError(f"{label} produced unexpected output: {section!r}")
    if "TASK:FAIL" in trace:
        raise RuntimeError(f"task smoke test failed: {trace}")
    markers = ["TASK:A1", "TASK:B1", "TASK:A2", "TASK:B2", "TASK:A3", "TASK:B3", "TASK:A4", "TASK:A5", "TASK:PASS"]
    position = 0
    for marker in markers:
        index = trace.find(marker, position)
        if index < 0:
            return False
        position = index + len(marker)
    return "BOOTFS:PASS" in trace


def main():
    qemu = shutil.which("qemu-system-x86_64")
    if not qemu:
        raise RuntimeError("qemu-system-x86_64 is required")
    parser = argparse.ArgumentParser()
    parser.add_argument("--no-mouse", action="store_true")
    options = parser.parse_args()
    features = "uefi-bin,bootfs-smoke,task-smoke"
    extra = []
    if options.no_mouse:
        extra.append("--no-default-features")
        features += ",linked-list-allocator"
    subprocess.run(
        ["cargo", f"+{os.environ.get('RUST_TOOLCHAIN', 'nightly-2026-08-01')}",
         "build", "--release", "--target", "x86_64-unknown-uefi",
         *extra, "--features", features],
        cwd=ROOT, check=True,
    )
    with tempfile.TemporaryDirectory(prefix="agnostos-milestone-") as directory:
        directory = Path(directory)
        boot = directory / "esp/EFI/BOOT"
        boot.mkdir(parents=True)
        shutil.copy2(ROOT / "target/x86_64-unknown-uefi/release/agnostos.efi", boot / "BOOTX64.EFI")
        trace = directory / "guest.trace"
        errors = directory / "qemu.log"
        with errors.open("w") as stderr:
            process = subprocess.Popen(
                [qemu, "-bios", str(ROOT / "bios/OVMF.4m.fd"),
                 "-drive", f"if=none,id=esp,format=raw,file=fat:ro:{directory / 'esp'},readonly=on",
                 "-device", "virtio-blk-pci,drive=esp",
                 "-display", "none", "-serial", "none", "-monitor", "none",
                 "-chardev", f"file,id=trace,path={trace}",
                 "-device", "isa-debugcon,iobase=0xe9,chardev=trace"],
                cwd=ROOT, stderr=stderr,
            )
            try:
                deadline = time.monotonic() + 20
                while time.monotonic() < deadline and process.poll() is None:
                    output = trace.read_text(errors="replace") if trace.exists() else ""
                    if check_trace(output):
                        print("QEMU bootfs and task smoke tests passed")
                        return
                    time.sleep(0.05)
                output = trace.read_text(errors="replace") if trace.exists() else ""
                raise RuntimeError(f"guest did not finish smoke tests: {output!r}; QEMU: {errors.read_text()}")
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(f"QEMU milestone smoke test failed: {error}", file=sys.stderr)
        sys.exit(1)
