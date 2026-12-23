#!/usr/bin/env python3
"""Build BlackBoldOS: the ESP dir that QEMU boots from, and disk.img with the files.

An existing disk.img keeps its files, only the programs in /bin are replaced."""
import functools, os, pathlib, shutil, subprocess, sys, tarfile, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
KERNEL = TARGET / "x86_64-unknown-none" / "release" / "blackboldos"
ESP = ROOT / "esp"
DISK = ROOT / "disk.img"
DISK_MIB = 64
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


def make_esp():
    if ESP.exists():
        shutil.rmtree(ESP)
    (ESP / "EFI" / "BOOT").mkdir(parents=True)
    (ESP / "boot" / "limine").mkdir(parents=True)
    shutil.copy(BOOTX64, ESP / "EFI" / "BOOT" / "BOOTX64.EFI")
    shutil.copy(KERNEL, ESP / "boot" / "blackboldos.elf")
    shutil.copy(ROOT / "limine.conf", ESP / "boot" / "limine" / "limine.conf")


@functools.cache
def disk_tool():
    """the tool that makes disk images runs on this computer, not in BlackBoldOS"""
    about = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    host = next(line[6:] for line in about.splitlines() if line.startswith("host: "))
    run("cargo", "build", "--release", "-p", "disk", "--target", host)
    return TARGET / host / "release" / ("disk.exe" if os.name == "nt" else "disk")


def make_disk(path=DISK):
    tool = disk_tool()
    if not path.exists():
        run(tool, "create", path, DISK_MIB)
    run(tool, "add", path, ROOT / "rootfs")


def build():
    run("cargo", "build", "--release")
    ensure_limine()
    make_esp()
    make_disk()


if __name__ == "__main__":
    build()
    print("build ok, start it with: python scripts/run.py")
