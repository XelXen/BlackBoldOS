#!/usr/bin/env python3
"""Build BlackBoldOS: the ESP dir that QEMU boots from, and disk.img with the files.

An existing disk.img keeps its files, only the programs that come with BlackBoldOS
and their help pages are replaced."""
import functools, json, os, pathlib, shutil, subprocess, sys, tarfile, urllib.request

import vm

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
ESP = ROOT / "esp"
DISK = ROOT / "disk.img"
DISK_MIB = 64
STAGE = TARGET / "disk"  # what goes on the disk
LIMINE_DIR = ROOT / "limine-bin"
BOOTX64 = LIMINE_DIR / "BOOTX64.EFI"
LIMINE_URL = "https://github.com/Limine-Bootloader/Limine/releases/latest/download/limine-binary.tar.gz"


def run(*cmd):
    cmd = [str(c) for c in cmd]
    print("+", " ".join(cmd), flush=True)
    if subprocess.run(cmd, cwd=ROOT).returncode != 0:
        sys.exit("build failed")


def ensure_limine():
    if BOOTX64.exists():
        return
    LIMINE_DIR.mkdir(exist_ok=True)
    tgz = LIMINE_DIR / "limine-binary.tar.gz"
    if not tgz.exists():
        print(f"downloading limine {LIMINE_URL}")
        urllib.request.urlretrieve(LIMINE_URL, tgz)
    print("extracting BOOTX64.EFI")
    with tarfile.open(tgz, "r:gz") as tf:
        for m in tf.getmembers():
            if m.name.endswith("BOOTX64.EFI"):
                BOOTX64.write_bytes(tf.extractfile(m).read())
                break
    assert BOOTX64.exists(), "BOOTX64.EFI not found in tar"


@functools.cache
def programs():
    """compiles everything. asks cargo what came out of it, so that nobody has to
    keep a list: [(name, folder of its crate, source file, program)]"""
    cmd = ["cargo", "build", "--release", "--message-format=json-render-diagnostics"]
    print("+", " ".join(cmd), flush=True)
    r = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, encoding="utf-8")
    if r.returncode != 0:
        sys.exit("build failed")
    found = []
    for line in r.stdout.splitlines():
        m = json.loads(line)
        if m.get("executable"):
            crate = pathlib.Path(m["manifest_path"]).parent
            found.append((m["target"]["name"], crate, m["target"]["src_path"], m["executable"]))
    return found


def make_esp():
    kernel = next(path for _, crate, _, path in programs() if crate == ROOT)
    ensure_limine()
    if ESP.exists():
        shutil.rmtree(ESP)
    (ESP / "EFI" / "BOOT").mkdir(parents=True)
    (ESP / "boot" / "limine").mkdir(parents=True)
    shutil.copy(BOOTX64, ESP / "EFI" / "BOOT" / "BOOTX64.EFI")
    shutil.copy(kernel, ESP / "boot" / "blackboldos.elf")
    shutil.copy(ROOT / "limine.conf", ESP / "boot" / "limine" / "limine.conf")


@functools.cache
def disk_tool():
    """the tool that makes disk images runs on this computer, not in BlackBoldOS"""
    about = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    host = next(line[6:] for line in about.splitlines() if line.startswith("host: "))
    run("cargo", "build", "--release", "-p", "disk", "--target", host)
    return TARGET / host / "release" / ("disk.exe" if os.name == "nt" else "disk")


def make_disk(path=DISK, tests=False):
    shutil.rmtree(STAGE, ignore_errors=True)
    for name, crate, source, program in programs():
        if crate == ROOT or crate.name == "selftest" and not tests:
            continue
        folder = STAGE / ("test" if crate.name == "selftest" else "bin")
        folder.mkdir(parents=True, exist_ok=True)
        shutil.copy(program, folder / name)
        if folder.name == "bin":
            # the comment at the top of the source is the help page
            lines = open(source, encoding="utf-8").read().splitlines()
            lines = [line[4:] for line in lines[: next(i for i, l in enumerate(lines) if l[:3] != "//!")]]
            (STAGE / "share" / "help").mkdir(parents=True, exist_ok=True)
            (STAGE / "share" / "help" / name).write_text("\n".join(lines) + "\n", "utf-8", newline="\n")
    tool = disk_tool()
    if not path.exists():
        run(tool, "create", path, DISK_MIB)
    run(tool, "sync", path, STAGE)
    run(tool, "add", path, ROOT / "rootfs")


def build():
    vm.check_free(DISK)
    make_esp()
    make_disk()


if __name__ == "__main__":
    build()
    print("build ok, start it with: python scripts/run.py")
