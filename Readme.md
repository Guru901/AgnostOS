<div align="center">
  <h1>AgnostOS</h1>
  <p>A small UEFI operating system written in Rust, built primarily as a learning project.</p>
</div>


## Prerequisites

You will need:

- A recent Rust toolchain with Cargo and `rustup`.
- The `x86_64-unknown-uefi` Rust target.
- QEMU with the `qemu-system-x86_64` executable available on your `PATH`.
- Bash to run the provided build script.

Install the pinned nightly toolchain and its UEFI target once:

```sh
rustup toolchain install nightly-2026-08-01 --profile minimal
rustup target add x86_64-unknown-uefi --toolchain nightly-2026-08-01
```

The repository includes the UEFI firmware image required by the run script at
`bios/OVMF.4m.fd`.

## Build and run

From the repository root, run:

```sh
./scripts/build.sh
```

The script builds the release UEFI executable, creates a temporary EFI System
Partition under `esp/`, and launches it in QEMU. Close the QEMU window to stop
the emulator. Generated files in `target/` and `esp/` are ignored by Git.

To build without launching QEMU:

```sh
cargo build --release --target x86_64-unknown-uefi --features uefi-bin
```

The resulting UEFI executable is written to:

```text
target/x86_64-unknown-uefi/release/agnostos.efi
```

## Profile the guest in QEMU

Run the profiling build from the repository root:

```sh
./scripts/profile.sh
```

The script runs QEMU headlessly, waits for the shell-ready signal, types a
default command set (`taskinfo`, `uptime`, `history`, `font 24`), sends
`shutdown`, and renders the report. Functions in modules marked with
`profiled_module` are recorded. The output defaults to `flamegraph.html` in the
repository root. Pass a different output path first and override the commands
with repeated `--command` options:

```sh
./scripts/profile.sh /tmp/boot-profile.html --command taskinfo --command uptime --command "font 24"
```

For an external module file, use `profiled_module` on its declaration to
instrument all functions in that file when profiling is enabled:

```rust
#[cfg_attr(
    feature = "profiling",
    agnostos_profile_macro::profiled_module("src/console/mod.rs")
)]
pub mod console;
```

Exclude individual functions with
`#[cfg_attr(feature = "profiling", agnostos_profile_macro::not_profiled)]`.
The file path is relative to the crate root. `const fn` bodies are left alone.

To package the UEFI executable as a bootable UEFI ISO:

```sh
./scripts/build-iso.sh
```

The ISO is written to `target/agnostos.iso`. You can test it in QEMU with:

```sh
qemu-system-x86_64 -bios ./bios/OVMF.4m.fd -cdrom target/agnostos.iso
```

Attach the RTL8139 with QEMU's user-mode network backend to use `ping`:

```sh
qemu-system-x86_64 -bios ./bios/OVMF.4m.fd -cdrom target/agnostos.iso \
  -netdev user,id=net0 -device rtl8139,netdev=net0
```

The current network configuration targets QEMU user networking (`10.0.2.15`,
gateway `10.0.2.2`, DNS `10.0.2.3`). The shell accepts an IPv4 address or a
hostname, for example `ping 10.0.2.2` or `ping example.com`.
QEMU's user-mode backend may restrict ICMP to the local gateway depending on
host permissions; DNS lookups use its built-in DNS forwarder.

The ISO contains the standard removable-media path
`EFI/BOOT/BOOTX64.EFI`, so it can also be written to suitable UEFI optical
media or used as a source for further USB-image packaging. The ISO builder
requires `mkfs.fat`, `mtools`, and `mkisofs`.

## Tests

Run the host test suite with:

```sh
./scripts/test.sh
```

When QEMU is installed, this also runs a QEMU smoke test that injects keyboard
and mouse events through QEMU's input API. It verifies normal keys,
modifiers, arrow-key ordering, live keyboard-queue overflow handling, and a
valid PS/2 mouse-motion packet. Run it directly with:

```sh
python3 scripts/qemu-input-smoke.py
```

## Project status

This is an experimental learning project, not a production operating system.
See the [kernel readiness checklist](docs/KERNEL_READINESS.md) for the current
kernel boundary and the work required for a more complete operating-system
kernel.

## Contributing

Contributions are welcome. Please read the [contribution guidelines](Contributing.md)
before opening a change. For a new feature or a large architectural change,
discuss the direction with the maintainers first.

## License

AgnostOS is licensed under the GNU General Public License v3.0 or later (GPL-3.0-or-later).

See the [LICENSE](LICENSE) file for details.

## Read-only boot filesystem

The build script packages the contents of `bootfs/` into an uncompressed ustar
archive and embeds the archive in the UEFI kernel executable. After heap
initialization, the kernel unpacks it into a read-only in-memory filesystem.
Add or edit files and directories under `bootfs/` and rebuild to include them.
The packer supports regular files and directories with paths up to 100 bytes.
No manifest edits are needed.

```text
ls
ls /docs
cat /welcome.txt
cat /docs/about.txt
```


### Shared filesystem interface

The kernel mounts bootfs as the root filesystem at startup. Shell commands use
the `vfs::FileSystem` interface for reads and directory listings. The interface
also exposes metadata with file type and byte size. Future read-only filesystem
implementations can implement the same trait. This initial interface supports a
single root mount.

### Cooperative tasks and filesystem smoke tests

Use `stat <path>` to display file type and size. Paths may be quoted as with
`ls` and `cat`.

On the UEFI kernel, `Scheduler::spawn_stackful` runs a function on its own
heap-backed stack. It may call `task::yield_now()`, `task::sleep_until(tick)`
or `task::block()` and later resume with its local variables intact. Returning
from the function finishes the task. The scheduler can wake blocked tasks and
reap finished ones. Scheduling is cooperative and single-core. Tasks can use
`task::with_scheduler` for short scheduler operations while running. Dispatch
must be called outside that closure.

Run `python3 scripts/qemu-milestone-smoke.py` to verify bootfs commands,
stackful yields, timer wakeups, and task completion in QEMU. Pass
`--no-mouse` to exercise the kernel without the mouse feature.


Tasks can call `task::join(id)` to wait for another task to finish. Joining a
cancelled task returns `TaskCancelled`. Invalid IDs and wait cycles return
errors. Joining leaves the target available for explicit reaping.
