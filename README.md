# BlackBoldOS

Small operating system in Rust, from scratch. Boots via Limine (UEFI) in QEMU, keeps files on its own filesystem, and has a shell, a text editor and an interpreter for [Crisp](https://github.com/XelXen/crisp). So you can write programs on it and run them right there.

Verified in QEMU only. No real hardware tested.

![a crisp program in the editor](docs/edit.png)

## What works (v0.2)

- Programs run in ring 3 with their own memory, preemptive. One that crashes only takes itself down
- BoldFS, a filesystem with directories and a journal. Pull the plug whenever you like
- Shell with pipes, redirects, wildcards, background programs, scripts, history and tab completion, plus 44 commands
- `edit`: text editor with colors, selections, undo, find and replace, several files. F5 runs a Crisp program
- `crisp`: the whole language, passes the same tests as the version in Go
- `dive`: into the Mandelbrot set, as deep as you like, and every point is right (new, not in v0.2)
- 1280x800 screen with anti-aliased letters and 24-bit colors, PS/2 keyboard. The serial line shows the same at the same time

## Build

Needs Rust stable + `x86_64-unknown-none` target, and Python 3:

```
rustup target add x86_64-unknown-none
python scripts/build.py
```

Downloads the Limine binary tar (≈2 MB) to `limine-bin/` on first run, then makes

- `esp/`: what the firmware boots from. Limine, the kernel, its config
- `disk.img`: 64 MiB of BoldFS with the programs, their help pages and `rootfs/`

Building again replaces the programs on `disk.img`. Your own files on it stay, delete `disk.img` to start over.

`LNK1104: cannot open file` on Windows means that the path of this folder is too long, the linker gives up at 260 characters. Move it, or set `CARGO_TARGET_DIR` to a short one.

## Run

Needs QEMU + OVMF (`edk2-x86_64-code.fd` ships with QEMU on Windows, or `/usr/share/OVMF` on Linux).

```
python scripts/run.py             # in a window
python scripts/run.py --serial    # in this terminal, ctrl-] pulls the plug
```

Builds first, `--no-build` doesn't. Uses the cpu's virtualization if there is any (WHPX, KVM, HVF), `--accel tcg` emulates everything. 128 MiB of memory are enough, `--memory` says how many.

`halt` switches the machine off, `reboot` starts it again.

Manual QEMU (Windows example):

```
"C:\Program Files\qemu\qemu-system-x86_64.exe" -M q35 -m 512 -accel whpx -accel tcg -drive if=pflash,unit=0,format=raw,file="C:\Program Files\qemu\share\edk2-x86_64-code.fd",readonly=on -drive format=raw,file=fat:rw:esp -drive format=raw,file=disk.img
```

## First steps

```
/home> help                          all commands, 'help ls' tells more about one
/home> edit hello.crisp              write a program, F5 runs it, ctrl-q leaves
/home> examples/mandelbrot.crisp     what ends with .crisp or .sh just runs
/home> crisp                         line by line, :quit leaves
/home> grep -n sleep examples/* | sort > found.txt
/home> dive                          z and the arrows choose a quarter, enter zooms in
```

![the shell and crisp](docs/shell.png)

In the editor F1 shows all keys. The most important ones are what you know from elsewhere: ctrl-s saves, ctrl-z undoes, ctrl-x/c/v, ctrl-f finds, ctrl-r replaces, shift selects. When a Crisp program has a mistake the editor goes to its line.

![dive, 52 steps deep](docs/dive.png)

ctrl-c stops a program, `ctrl-\` also one that wants all keys for itself. shift + page up scrolls back.

| | |
|---|---|
| `/home` | your files, `~` in the shell |
| `/bin` `/share/help` | programs and their help pages, new with every build |
| `/dev` | `null` `zero` `random` `tty` |
| `/proc` | what the kernel knows: `log` `memory` `processes` `disk` `screen` `pci` `uptime` `version` |

To get files in and out while the machine is off, there is a tool in `target/<your rust host>/release/`:

```
disk ls disk.img home
disk get disk.img home/hello.crisp hello.crisp    # out
disk sync disk.img folder home                    # in: everything in that folder
```

## Where is what

| | |
|---|---|
| `src/` | the kernel: memory, processes, syscalls, drivers |
| `crates/abi` | what kernel and programs agree on: 32 syscalls, errors, flags |
| `crates/boldfs` | the filesystem. the same code runs in the kernel, in `tools/disk` and in tests |
| `crates/term` | the terminal emulator behind the screen |
| `user/rt` | library for programs: files, processes, line editing, patterns, drawing, arithmetic |
| `user/sh` `user/crisp` `user/edit` `user/dive` | the big programs |
| `user/tools` | the small ones, one file each |
| `user/selftest` | tries to break the kernel from the outside |
| `rootfs/` | files for a new disk |

No dependencies outside of this repo, only Limine to boot and DejaVu Sans Mono for the letters.

A new command is one file, like `user/tools/src/bin/hi.rs`. The comment at the top is its help page:

```rust
//! hi [name]: says hello

#![no_std]
#![no_main]

use rt::*;

rt::main!(main);

fn main() {
    let name = args().get(1).copied().unwrap_or("you");
    println!("hello {name}");
}
```

## How it works

Boot: OVMF → `EFI/BOOT/BOOTX64.EFI` (Limine) → `boot/blackboldos.elf` (`_start`) → serial → GDT, IDT, `int3` test → memory → screen, ACPI, APIC, keyboard → timer and interrupts on → disk → `/bin/sh`. Without a disk, or without `/bin/sh` on it, a tiny shell inside of the kernel takes over.

Memory: the kernel sits in the upper half (`0xffffffff80000000`), every program has the lower half for itself. Pages appear when they are touched, code can't be written and data can't be run. When memory is full the program that wants more ends, not the machine.

Programs: round robin, a turn is 4 ms at most. The kernel itself is never interrupted by another program, so it needs few locks. Syscalls are `syscall` with the number in `rax`, see `crates/abi`.

Terminal: the screen and the serial line show the same, so everything gets the size that fits on both. The kernel asks the terminal at the other end of the line for its size. That one can also send a new size at any time, like xterm does it: `ESC [ 8 ; rows ; columns t`. For programs that is one more key. So is a click, if a program asks for them with `ESC [ ? 1000 h` and `ESC [ ? 1006 h`.

BoldFS: 4 KiB blocks, inodes with direct, single and double indirect pointers (files up to 4 GiB), hard links. Changes are collected for up to a second, then written like this: file contents first, then all changed metadata into the journal with a checksum, then to its real place. After a power cut everything is as it was after the last complete round, only a file that was being written over in place can have some of its new contents already. `edit` writes a new file and swaps it in, so it's always the old text or the new one. `sync` doesn't wait for the second.

`dive`: the color of a point says after how many rounds of z² + c it is at least 2 away from 0. Usual numbers have 53 bits, deep down that isn't enough, and one wrong bit can be a wrong color. So one point of a view is calculated with as many bits as it takes, and the others only remember how far away they are from it. For that 53 are enough at any depth, and as long as they are close, many rounds can be done at once. Next to each point goes a bound for how wrong it can be by now. If that is too much to be sure, this point gets all bits as well. And if a point comes back to where it was before, closely enough, then it stays inside for sure. The two loops are written in SSE2, for two points at a time.

Linker aligns `.text`/`.rodata`/`.data`/`.bss` to 4 KiB pages or Limine panics (`PHDRs sharing page`). Requests (base rev 6) live in writable `.data` or the bootloader can't fill `response`. `relocation-model=static` + `code-model=kernel` avoids dynamic PHDRs.

## Test

```
python scripts/smoke.py
```

Boots a machine for each of the 15 tests, with virtualization and without, several at once, and talks to them over the serial line: commands, typing, the PS/2 keyboard, long pastes, a new size in the middle of everything, ctrl-c, the editor, a dive, all Crisp cases, a pulled plug, a broken disk. Takes about 20 s, exits 0 on `SMOKE PASS`. `smoke.py editor` runs only that one.

What doesn't need a machine is tested on the host (put yours in, `rustc -vV` says it):

```
cargo test --target x86_64-pc-windows-msvc -p boldfs -p term -p rt
cargo test --target x86_64-pc-windows-msvc --lib -p sh -p crisp -p edit -p dive
```

BoldFS gets its power cut after every single write there. The editor gets random keys, and its screen has to look the same as if it was drawn from scratch. `dive` is compared with the simplest big numbers there are, on its way down to 560 steps, and so is how wrong it thinks it is. `-- --ignored` does that for a minute.

`tests/crisp/` is a copy of the cases from the Crisp repo. New ones belong there first.

## Limitations, honest

- QEMU q35 + OVMF only. No BIOS, no real HW, no other arch.
- One cpu core. No networking, no USB, no sound.
- No users and no permissions, every program may change every file.
- Disks: SATA (AHCI) only, and everybody waits while the disk works. File contents have no checksums.
- PS/2 keyboard with US layout. Over the serial line you can type whatever your terminal can.
- The font has latin, greek, cyrillic, lines and a few symbols. Every letter is one cell wide, so emoji and CJK are boxes on the screen and can look crooked over the serial line.
- `dive` stops after 2^20 rounds, what isn't out by then is black. Around a few famous points most of a view needs that many, and it takes a minute or more until all of it is there.
- `edit` keeps whole files in memory, 16 MiB at most. What isn't text it only shows.
- Rebooting hangs in the firmware with WHPX, `run.py` starts QEMU again instead.
- QEMU's own `-serial stdio` loses keys on Windows, use `run.py --serial`.

See `TODO.md`, `CHANGELOG.md`.
