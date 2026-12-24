# Changelog

## v0.3 (in progress)

- `dive`: into the Mandelbrot set, quarter by quarter, as deep as you like, and every point is right. z brings up the selector, the arrows choose, enter zooms in, tab goes back out. `dive --print` gives the numbers instead
- Clicks are keys too, if a program asks the terminal for them with `ESC [ ? 1000 h` and `ESC [ ? 1006 h`
- Programs can use 24-bit colors. Only the one that changes is sent, so pictures take less time on a slow line
- The terminal at the other end of the serial line can send a new size at any time, `ESC [ 8 ; rows ; columns t` like xterm. `less` and `edit` follow at once
- When the screen gets lower, the lines that no longer fit go to the scrollback. Before they were lost
- After `ctrl-\` the terminal is really back to normal. `edit` left marks around everything that was pasted later

## v0.2 (2026-12-23)

- Screen: 1280x800 and up, anti-aliased DejaVu Sans Mono, 24-bit colors, scrollback with shift + page up. Shows the same as the serial line
- Terminal emulator as its own crate (`crates/term`), tests run on the host
- PS/2 keyboard, sends what xterm would send
- Serial input by interrupt: no more lost bytes, no more slow typing in the tests. Long pastes wait until somebody has read them
- Memory: page allocator, heap, kernel stacks with a guard page
- All exceptions handled, panics show registers, on the screen too
- ACPI power off and reboot, APIC timer, clock from TSC + firmware date
- Limine base revision 6
- BoldFS (`crates/boldfs`): crash-safe filesystem, tested on the host with a power cut at every write
- AHCI (SATA) driver, mounts the first BoldFS disk or GPT partition it finds
- programs run in ring 3 with their own memory: preemptive round robin, pipes, files, about 30 syscalls (`crates/abi`)
- a program that crashes, eats all memory or overflows its stack only takes itself down, /proc/log says why
- `/dev` (null zero random tty) and `/proc` (log memory processes ...) are made up by the kernel
- shell with pipes, redirects, wildcards, scripts, background programs, history and completion
- 44 small commands, one file each in `user/tools/src/bin`. `help` shows the comment at the top of that file
- ctrl-c stops the program in front, `ctrl-\` even one that wants to have every key
- `crisp`: the whole [Crisp](https://github.com/XelXen/crisp) language, with the same tests as the version in Go. `crisp` alone is a prompt, `hello.crisp` runs the file
- `edit`: text editor with colors, selections, undo, find and replace, several files. F5 runs a crisp program and goes to the line of a mistake
- `/home/examples` on every new disk: game of life, mandelbrot, notes, a shell script and a few more
- the old shell in the kernel is still there for when the disk is broken
- `tools/disk` makes disk images on the host and looks into them, `scripts/build.py` uses it for `disk.img`
- `scripts/run.py` opens a window, or connects this terminal with `--serial`, also on Windows
- `scripts/smoke.py` waits for answers instead of sleeping, one machine per test, several at once, with virtualization and without

## v0.1-dev (unreleased -> 2026-10-11)

- Boot Limine UEFI in QEMU, banner over serial
- GDT (Limine layout) + IDT (`#DE`, `#BP` returns, `#DF`, `#GP`, `#PF`), `int3` self-test
- Serial `print!`, panic to serial, `\r\n` fix
- Bounded line input (128, truncate, backspace, ignore ESC)
- Shell: `help`, `echo`, `about`, `version`, `mem`, `clear`, `halt`, `reboot` (8042, QEMU-only)
- `mem`: honest dump of Limine memmap, `checked_add` usable total, null guards
- `scripts/build.py` (ESP via `fat:rw:`), `scripts/run.py`, `scripts/smoke.py` (banner + commands)
- Linker: 4 KiB align, requests in writable `.data`, `relocation-model=static`

Earlier (2025):

- 2025-06-05: freestanding stub
- 2025-06-13: first Limine request (rev 0, wrong section)
- 2025-07-25: serial prints, banner (divisor + rev 3 fix)
- 2025-09-05: fix ELF PHDR sharing page
- 2025-10-03: GDT/IDT stubs
- 2025-11-14: console input (overflow bug)
- 2025-12-05: shell, empty-line guard

2026:

- 2026-02-13: mem rough dump (request ID was off by a nibble, fixed)
- 2026-03-06: honest mem reporting
- 2026-04-17: `clear`, `halt`
- 2026-05-15: `reboot`
- 2026-07-10/24: smoke tests
- 2026-08-14: repro build
- 2026-09-04: warning cleanup, boundary fixes
