#!/usr/bin/env python3
"""Smoke test: build, boot in QEMU, type commands and check what comes back.

    python scripts/smoke.py [--no-build] [name of a test ...]

Every test gets its own machine. Several run at the same time.
"""
import argparse, concurrent.futures, pathlib, shutil, subprocess, sys, tempfile, time, traceback

import build, vm

TESTS = {}


def test(f):
    TESTS[f.__name__] = f
    return f


def boot(m):
    m.wait_for("boot ok", 30)
    m.wait_for("idt ok")
    m.wait_for("disk ok")
    m.wait_for("> ")


def disk(m, *args):
    """look into the disk image of a machine from the outside"""
    r = subprocess.run([build.disk_tool(), args[0], m.disk, *args[1:]], capture_output=True, text=True)
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout


@test
def commands(m):
    boot(m)
    assert "commands:" in m.run("help")
    assert "smoke-ok" in m.run("echo smoke-ok")
    assert "BlackBoldOS v" in m.run("version")
    assert "minimal" in m.run("about")
    assert "usable total" in m.run("mem")
    assert "unknown command: nope" in m.run("nope")
    assert m.run("").strip() == ""


@test
def line_input(m):
    boot(m)
    assert m.run("echo abc\x7fX") == "abX\n"
    assert m.run("echo a\x1b[Db") == "ab\n"  # arrow keys do nothing here
    m.send("echo gone\x03")
    m.wait_for("> ")
    long = "x" * 300
    assert m.run("echo " + long) == long + "\n"
    # used to lose bytes: 2000 of them as fast as the line can take it
    m.send("echo one more line\r" * 100)
    for _ in range(100):
        assert "one more line" in m.wait_for("\n> ")


@test
def keyboard(m):
    boot(m)
    m.keys("e", "c", "h", "o", "spc", "shift-h", "i", "shift-1", "x", "backspace", "ret")
    assert "\nHi!\n" in m.wait_for("\n> ")


@test
def files(m):
    boot(m)
    assert "BlackBold" in m.run("disk")
    assert "home/" in m.run("ls")
    assert "Welcome to BlackBoldOS!" in m.run("cat /home/welcome.txt")
    assert "no such file" in m.run("cat /nope")
    m.kill_machine()
    assert "not shut down properly" in disk(m, "check")


@test
def power_off(m):
    boot(m)
    m.send("halt\r")
    assert m.exited(), "still running"
    report = disk(m, "check")
    assert "no problems" in report and "properly" not in report, report


@test
def panic_message(m):
    boot(m)
    m.send("panic\r")
    m.wait_for("PANIC")
    m.wait_for("you asked for it")


def run(name, accel, template):
    start = time.time()
    with tempfile.TemporaryDirectory(prefix="blackbold-", ignore_cleanup_errors=True) as folder:
        try:
            image = pathlib.Path(folder) / "disk.img"
            shutil.copy(template, image)
            with vm.Machine(image, accel) as m:
                TESTS[name](m)
            result = None
        except Exception:
            result = traceback.format_exc()
    return name, accel, time.time() - start, result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--no-build", action="store_true")
    p.add_argument("--accel", help="only this one, default is the fast one plus tcg")
    p.add_argument("tests", nargs="*", metavar="test", help=", ".join(TESTS))
    args = p.parse_args()
    if not args.no_build:
        build.build()
    folder = tempfile.TemporaryDirectory(prefix="blackbold-")
    template = pathlib.Path(folder.name) / "disk.img"  # not the user's one
    build.make_disk(template)
    failed = 0
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        accels = [args.accel] if args.accel else vm.accelerators()
        jobs = [pool.submit(run, t, a, template) for t in args.tests or TESTS for a in accels]
        for job in concurrent.futures.as_completed(jobs):
            name, accel, seconds, error = job.result()
            print(f"{'FAIL' if error else 'PASS'}: {name} on {accel}, {seconds:.1f} s", flush=True)
            if error:
                failed += 1
                print("    " + error.replace("\n", "\n    "), flush=True)
    print(f"SMOKE {'FAIL' if failed else 'PASS'}, {len(jobs) - failed} of {len(jobs)}")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
