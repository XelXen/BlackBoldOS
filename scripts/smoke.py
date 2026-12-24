#!/usr/bin/env python3
"""Smoke test: build, boot in QEMU, type commands and check what comes back.

    python scripts/smoke.py [--no-build] [name of a test ...]

Every test gets its own machine. Several run at the same time.
"""
import argparse, concurrent.futures, pathlib, re, shutil, subprocess, sys, tempfile, time, traceback

import build, terminal, vm

TESTS = {}
# changes to the disk before the machine starts
BEFORE = {
    "rescue": lambda image: disk(image, "rm", "/bin/sh"),
    "crisp": lambda image: crisp_cases_on(image),
}


def test(f):
    TESTS[f.__name__] = f
    return f


def boot(m):
    m.wait_for("boot ok", 30)
    m.wait_for("idt ok")
    m.wait_for("disk ok")
    m.wait_for("/home> ")


def disk(image, command, *args):
    """look into a disk image from the outside"""
    r = subprocess.run([build.disk_tool(), command, image, *args], capture_output=True, encoding="utf-8")
    assert r.returncode == 0, r.stdout + r.stderr
    return r.stdout


def expect(m, *pairs):
    """type every command and compare what it prints"""
    for line, wanted in pairs:
        got = m.run(line)
        assert got == wanted, f"{line}\ngave:   {got!r}\nwanted: {wanted!r}"


@test
def commands(m):
    boot(m)
    help = m.run("help")
    for name in ["help", "echo", "about", "version", "mem", "clear", "halt", "reboot", "ls", "cat"]:
        assert f"\n  {name} " in "\n" + help, f"{name} is not in: {help}"
    assert "reads what a writes" in m.run("help sh")
    assert "smoke-ok" in m.run("echo smoke-ok")
    assert "BlackBoldOS v" in m.run("version")
    assert "written from scratch" in m.run("about")
    assert "usable total" in m.run("mem")
    assert "nope: no such command" in m.run("nope")
    assert "BlackBold" in m.run("df")
    assert m.run("") == ""


@test
def typing(m):
    boot(m)
    expect(m, ("echo abc\x7fX", "abX\n"), ("cho hi\x01e", "hi\n"), ("echo a\x1b[Db", "ba\n"))
    m.send("echo gone\x03")
    m.wait_for("\n/home> ")
    # up twice, but only what starts with "echo a"
    expect(m, ("echo b", "b\n"), ("echo a\x1b[A\x1b[A", "abX\n"))
    # tab completes commands and files
    expect(m, ("ec\tho", "ho\n"), ("head -1 /ho\twel\t", "Welcome to BlackBoldOS!\n"))
    # more than fits in one line
    m.send("echo " + "x" * 300 + "\r")
    m.wait_for("\n" + "x" * 300 + "\n")
    m.wait_for("/home> ")
    # a lone escape is a key too, even if it could be the start of an arrow key or of
    # the answer that the kernel is waiting for at the start
    for keys, shows in ("edit\r", "undo"), ("\x06", "find:"), ("\x1b", "undo"), ("\x11", "/home> "):
        m.send(keys)
        m.wait_for(shows)
    # used to lose bytes: 2000 of them as fast as the line can take it
    m.send("echo one more line\r" * 100)
    for _ in range(100):
        assert "one more line\none more line\n" in m.wait_for("\n/home> ")


@test
def keyboard(m):
    boot(m)
    m.keys("e", "c", "h", "o", "spc", "shift-h", "i", "shift-1", "x", "backspace", "ret")
    assert "\nHi!\n" in m.wait_for("\n/home> ")


@test
def paste(m):
    """much more than fits into any buffer, and all at once"""
    boot(m)
    text = "".join(f"{i} äöü {'.' * (i % 77)}\n" for i in range(700))
    size = f"{len(text.splitlines())} {len(text.split())} {len(text.encode())}"
    for start, ready, end in ("echo go; cat > a", "\ngo\n", "\x04"), ("edit b", "new file", "\x13\x11"):
        m.send(start + "\r")
        m.wait_for(ready)
        time.sleep(0.2)
        m.send(text.replace("\n", "\r") + end)
        m.wait_for("/home> ", 30)
    assert m.run("cat a | wc; cat b | wc").split() == (size + " " + size).split()
    assert m.run("cat a b | sort | uniq -c | grep -v '^ *2 ' | wc -l").strip() == "0"
    # nobody reads this, ctrl-c has to get through anyway
    m.send("sleep 60\r" + "x" * 20000 + "\x03")
    m.wait_for("/home> ")
    assert m.run("echo fine") == "fine\n"


@test
def resize(m):
    """the terminal at the other end can get a new size whenever it wants"""
    boot(m)
    size = lambda columns, rows: f"\x1b[8;{rows};{columns}t"
    screen = lambda: m.run("cat /proc/screen").split("pixels, ")[1].split(" letters")[0]
    assert screen() == "128 x 40"
    m.send("seq 500 | less\r")
    m.wait_for(" line 39 of 500")
    for n in range(8):
        # it comes in pieces of 8 letters, cut somewhere else each time. and the keys around
        # it still count: this closes the search again and goes down by one line
        close = [size(100, 20 + n), "\x1b"]
        m.send("/" + "x" * n + "".join(close if n % 2 else close[::-1]) + "\x1b[B")
        m.wait_for(f" line {20 + 2 * n} of 500")
    m.send(size(200, 100))  # there is no room for that on the screen
    m.wait_for(" line 47 of 500")
    m.send("\x1b")  # could be the start of one, but doesn't wait for the rest
    m.wait_for("/home> ")
    assert screen() == "128 x 40"
    # it is not "any key". then x would be in the text, and the editor would ask about it
    m.send("echo 'print(1 + 2);' > a.crisp; edit a.crisp\r")
    m.wait_for("1:1")
    m.send("\x1b[15~")
    m.wait_for("press any key")
    m.send(size(100, 30) + "x\x11")
    m.wait_for("/home> ")
    assert screen() == "100 x 30"
    # programs that only want lines don't notice anything, not even half of it
    m.send("cat > a\rone ")
    time.sleep(1.2)
    m.send("\x1b")
    time.sleep(0.2)
    m.send(size(80, 20)[1:] + "word\ran\x1b" + size(90, 25) + "other\r\x04")
    m.wait_for("/home> ")
    assert m.run("cat a") == "one word\nanother\n"
    assert screen() == "90 x 25"
    # and it counts at once, not only at the next prompt
    m.send("echo now; sleep 0.5; cat /proc/screen\r")
    m.wait_for("\nnow\n")
    m.send(size(70, 15))
    assert " 70 x 15 letters" in m.wait_for("\n/home> ")


@test
def shell(m):
    boot(m)
    missing = "cat: nope: no such file or directory\n"
    expect(
        m,
        ("echo one > a; echo two >> a; cat < a", "one\ntwo\n"),
        ("cat a a | sort | uniq -c", "      2 one\n      2 two\n"),
        ("true && echo yes || echo no; false && echo yes || echo no", "yes\nno\n"),
        ("false; echo $?; echo $?", "1\n0\n"),
        ("cat nope 2> errors; cat errors", missing),
        ("cat nope > both 2>&1; cat both", missing),
        ("cat nope | wc -c", missing + "       0\n"),
        ("touch b1.txt b2.txt 'b 3.txt'; echo b*.txt; echo 'b*'", "b 3.txt b1.txt b2.txt\nb*\n"),
        ("echo *.nope", "sh: no file fits *.nope\n"),
        ("echo 'a  b' \"c $? \" \\*  # comment", "a  b c 1  *\n"),
        ("echo 'echo $1 and $2; false; echo $?' > s.sh; s.sh x 'y z'", "x and y z\n1\n"),
        ("echo 'echo piped' | sh; sh -c 'exit 3'; echo $?", "piped\n3\n"),
        ("echo a |", "sh: something is missing at the end\n"),
    )
    out = m.run("sleep 0.2 & echo first; wait")
    assert "first\n[" in out and "sleep 0.2: done\n" in out, out
    m.run("cd /share", prompt="/share> ")
    assert m.run("pwd; cd nope", prompt="/share> ") == "/share\nsh: cd: nope: no such file or directory\n"
    m.run("cd")
    # a new one takes over when this one ends
    m.send("exit\r")
    m.wait_for("type 'help'")
    m.wait_for("/home> ")


@test
def tools(m):
    boot(m)
    expect(
        m,
        ("mkdir -p a/b/c; seq 12 > a/b/n; cp -r a z; rm -r a; mv z/b/n z/b/c; find z", "z\nz/b\nz/b/c\nz/b/c/n\n"),
        ("cat z/b/c/n | head -2; tail -n 2 z/b/c/n", "1\n2\n11\n12\n"),
        ("seq 12 | sort | head -3; seq 12 | sort -rn | head -1", "1\n10\n11\n12\n"),
        ("wc z/b/c/n", "      12      12      27  z/b/c/n\n"),
        ("grep -c 1 z/b/c/n; grep -n '^1$' z/b/c/n; seq 30 | grep -v '[0-8]'", "4\n1:1\n9\n"),
        ("seq 3 | tee x y | wc -l; cat x y | uniq | wc -l", "       3\n       6\n"),
        ("echo -n Hi! | hexdump", "00000000  48 69 21" + " " * 42 + "Hi!\n"),
        ("ln x x2; rm x; cat x2 | head -1; mv x2 z; rmdir z", "1\nrmdir: z: directory is not empty\n"),
        ("du -s z", "      20 KiB  z\n"),
        ("cp z y; mkdir z; ls z", "cp: z: is a directory, use -r\nmkdir: z: already exists\nb/  x2\n"),
        ("rm -r z; ls", "examples/    welcome.txt  y\n"),
        ("grep -l Welcome *.txt y; grep -rl nonsense /share || echo none", "welcome.txt\nnone\n"),
        ("ls -x", "ls: no option -x, try: help ls\n"),
        ("stat y | head -2; stat /dev/null", "y: file\n  size      6 bytes, 4 KiB on the disk\n/dev/null: device\n  size      0 bytes, 0 KiB on the disk\n"),
    )
    assert "0.2" in m.run("time sleep 0.2")
    # the pager has the screen for itself and gives it back
    m.send("seq 500 | less\r")
    m.wait_for(" of 500")
    m.send("/250\r")
    m.wait_for("250")
    m.send("Gq")
    m.wait_for("100%")
    m.wait_for("/home> ")


def left(text):
    """what programs have switched in the terminal and nobody has switched back. usually the
    cursor (25) is on and everything else is off"""
    modes = dict(re.findall(r"\x1b\[\?(\d+)([hl])", text))
    return {mode for mode, to in modes.items() if to != ("h" if mode == "25" else "l")}


@test
def interrupts(m):
    boot(m)
    m.send("yes | cat\r")
    m.wait_for("y\ny\n")
    m.send("\x03")
    m.wait_for("^C\n")
    m.wait_for("/home> ")
    start = time.time()
    m.send("sleep 60; echo not me\r")
    time.sleep(0.3)
    m.send("\x03")
    assert "not me" not in m.wait_for("^C\n").split("\n", 1)[1]
    assert time.time() - start < 5
    m.wait_for("/home> ")
    # programs in the background don't care, but can be killed
    pid = m.run("sleep 60 &").strip("[]\n")
    m.send("\x03")
    m.wait_for("/home> ")
    assert "sleep" in m.run("ps")
    m.run("kill " + pid)
    assert f"[{pid}] sleep 60: killed" in m.output + m.run("")
    assert "sleep" not in m.run("ps")
    # reading from the terminal, ctrl-d is the end of input
    m.send("cat -n\rabc\r\x04")
    m.wait_for("    1  abc\n")
    m.wait_for("/home> ")
    # ctrl-\\ ends a program that wants to have every key. it can't clean up any more
    for command, seen in ("less welcome.txt", "100%"), ("edit welcome.txt", "Welcome"), ("dive", "z: zoom in"):
        m.send(command + "\r")
        m.wait_for(seen)
        # run.py --serial has to know how to do that too, for when it pulls the plug
        assert left(m.output) and not left(m.output + terminal.LEAVE), (command, left(m.output + terminal.LEAVE))
        m.send("\x1c")
        m.wait_for("sh: killed")
        m.wait_for("/home> ")
        assert not left(m.output), (command, left(m.output))


@test
def selftest(m):
    boot(m)
    report = m.run("/test/selftest", timeout=60)
    assert "SELFTEST PASS" in report, report


def crisp_cases():
    """(name, input, program, output) of everything in tests/crisp"""
    for file in sorted((build.ROOT / "tests" / "crisp").glob("*.txt")):
        for case in ("\n" + file.read_text("utf-8")).split("\n=== ")[1:]:
            name, rest = case.split("\n", 1)
            keys = ""
            while rest.startswith("<<< "):
                line, rest = rest[4:].split("\n", 1)
                keys += line + "\n"
            program, wanted = rest.split("\n---\n")
            yield f"{file.stem}: {name}", keys, program, wanted.removesuffix("\n") + "\n"


def crisp_cases_on(image):
    with tempfile.TemporaryDirectory(prefix="blackbold-") as folder:
        folder = pathlib.Path(folder)
        script = ""
        for i, (_, keys, program, _) in enumerate(crisp_cases()):
            (folder / f"{i}.crisp").write_text(program, "utf-8", newline="")
            (folder / f"{i}.in").write_text(keys, "utf-8", newline="")
            script += f"crisp {i}.crisp < {i}.in; echo '--- end'\n"
        (folder / "all.sh").write_text(script, "utf-8", newline="")
        disk(image, "add", folder, "/test/crisp")


@test
def crisp(m):
    """everything that the version in go can do, and typing in a program"""
    boot(m)
    m.send("crisp\r")
    m.wait_for(">> ")
    for line, prompt, wanted in [
        ("fn add(a, b) {", ".. ", ""),
        ("return a + b; }", ">> ", "<fn>\n"),
        ("add(1, 2.5)", ">> ", "3.5\n"),
        ("nope", ">> ", "ERROR: undefined variable: nope (did you forget let?) (line 1)\n"),
        ('add("ä", "日本")', ">> ", "ä日本\n"),
    ]:
        got = m.run(line, prompt=prompt).removesuffix(prompt)
        assert got == wanted, f"{line} gave {got!r}"
    m.send("while true { }\r")
    time.sleep(0.3)
    m.send("\x03")
    m.wait_for("\n>> ")
    m.send("exit(7)\r")
    m.wait_for("/home> ")
    assert m.run("echo $?; echo 'print(1 + 1)' | crisp -") == "7\n2\n"
    # 0.5 on average
    dice = "let n = 0; let i = 0; while i < 999 { n = n + rand(); i = i + 1; } print(n > 400 && n < 600);"
    assert m.run(f"echo '{dice}' | crisp -") == "true\n"
    notes = "examples/notes.crisp add milk; examples/notes.crisp add tea; examples/notes.crisp done 1; cat notes.txt"
    assert m.run(notes) == "1. milk\n1. milk\n2. tea\n1. tea\ntea\n"
    assert "went well" in m.run("examples/tour.sh")

    m.run("cd /test/crisp", prompt="/test/crisp> ")
    m.run("sh all.sh > out; sync", prompt="/test/crisp> ", timeout=60)
    m.kill_machine()
    results = disk(m.disk, "get", "/test/crisp/out").split("--- end\n")
    cases = list(crisp_cases())
    assert len(results) == len(cases) + 1 > 100, len(results)
    for (name, _, program, wanted), got in zip(cases, results):
        assert got == wanted, f"{name}\n{program}\ngave:   {got!r}\nwanted: {wanted!r}"


@test
def editor(m):
    boot(m)
    f5 = "\x1b[15~"
    m.send("edit fib.crisp\r")
    m.wait_for("new file")
    m.send("fn fib(n) {\rif n < 2 { return n; }\rreturn fib(n - 1) + fib(n - 2);\r}\rprint(fib(15));" + f5)
    m.wait_for("610\n")
    m.wait_for("press any key")
    # after a mistake it goes to that line
    m.send(" \r\rnope;\x1b[1;5H" + f5)
    m.wait_for("ERROR: undefined variable: nope (did you forget let?) (line 7)\n")
    m.wait_for("press any key")
    m.send(" // no")
    m.wait_for("7:6")
    m.send(f5)
    m.wait_for("610\n")
    m.wait_for("press any key")
    # endless programs are not the end of the editor
    m.send(" \x1b[1;5F\rwhile true { }" + f5)
    m.wait_for("610\n")
    m.send("\x03\x03")
    m.wait_for("press any key")
    m.send(" \x0b\x11")  # deletes the line and wants to quit
    m.wait_for("fib.crisp?")
    m.send("y")
    m.wait_for("/home> ")
    program = "fn fib(n) {\n  if n < 2 { return n; }\n  return fib(n - 1) + fib(n - 2);\n}\nprint(fib(15));\n\n// nonope;\n"
    assert m.run("cat fib.crisp") == program
    assert m.run("ls -a").split() == [".history", "examples/", "fib.crisp", "welcome.txt"]
    # with the keyboard: take the first line to the end
    m.send("edit welcome.txt\r")
    m.wait_for("1:1")
    m.keys("shift-down", "ctrl-x", "ctrl-end", "ctrl-v", "ctrl-s")
    m.wait_for("saved")
    # it said saved, so nothing can happen to it any more
    m.kill_machine()
    report = disk(m.disk, "check")
    assert "no problems" in report, report
    first, *rest = (build.ROOT / "rootfs/home/welcome.txt").read_text("utf-8").splitlines()
    assert disk(m.disk, "get", "/home/welcome.txt").splitlines() == [*rest, first]


def rounds(x, y, e, limit):
    """the first n with |z| >= 2 after n rounds of z * z + c. c is (x + iy) * 2^-e"""
    bits = 2 * e + 100
    cx, cy = x << bits - e, y << bits - e
    zx, zy = cx, cy
    for n in range(1, limit):
        xx, yy = zx * zx, zy * zy
        if xx + yy >= 4 << 2 * bits:
            return n
        zx, zy = (xx - yy >> bits) + cx, (zx * zy >> bits - 1) + cy
    return limit


@test
def dive(m):
    """every point is right, also far below what usual numbers can say. and the keys work"""
    boot(m)
    m.send("dive\r")
    m.wait_for("z: zoom in  ctrl-c: end")
    # nothing is behind a veil as long as nobody has to choose
    veil = "2;30;32;40m"
    m.send("\x1b[B\r")
    time.sleep(0.5)
    m.receive(0)
    assert "\x1b[38;2;" in m.output and veil not in m.output
    # a button on a page can send this: whatever was going on, zoom in
    m.send("\x1b\x1b[<0;1;1mz\r")
    m.wait_for("tab: back out")
    m.send("\tz")
    m.wait_for("arrows: choose")
    assert veil in m.output
    m.send("\x1b[C\r")
    m.wait_for("1: 2 times closer")
    # a click, with the end of it right behind
    m.send("\x1b[<0;5;5M\x1b[<0;5;5m")
    m.wait_for("arrows:")
    m.send("\x1b[8;12;50t")
    m.wait_for("1: 2 times closer  arrows, enter, esc")
    m.send("\r" * 30)
    m.wait_for("times closer")
    m.send("\x03")
    m.wait_for("/home> ")
    # and now the numbers
    m.send("\x1b[8;40;128t")
    deep = "142333344113121412112111111232441111432311131121121212111121132211211222231331112223233211"
    for place, every in ("''", 5), (deep[:25], 5), (deep, 15):
        start, limit, *rows = m.run(f"dive --print {place} 40 20", timeout=30).splitlines()
        x, y, space, e = map(int, start.split())
        assert len(rows) == 20 and all(len(row.split()) == 40 for row in rows), rows
        points = [(x + column * space, y - row * space) for row in range(20) for column in range(40)]
        got = [int(n) for n in " ".join(rows).split()]
        assert len(set(got)) > 20, got[:40]
        for i in range(0, 800, every):
            right = rounds(*points[i], e, int(limit))
            assert got[i] == right or points[i][1] == 0, f"{place}: point {i} has {got[i]}, not {right}"
    for wrong in "dive 125", "dive --print 1 9", "dive --print 1 0 9":
        assert "dive: " in m.run(wrong)


@test
def power_cut(m):
    """what was synced is still there, and nothing is broken"""
    boot(m)
    m.run("mkdir new; seq 20000 > new/numbers; sync; seq 20000 > new/more; rm welcome.txt")
    m.kill_machine()
    report = disk(m.disk, "check")
    assert "not shut down properly" in report and "no problems" in report, report
    assert disk(m.disk, "get", "/home/new/numbers").split() == [str(n) for n in range(1, 20001)]


@test
def power_off(m):
    boot(m)
    m.run("echo hello > file")
    m.send("halt\r")
    assert m.exited(), "still running"
    report = disk(m.disk, "check")
    assert "no problems" in report and "properly" not in report, report
    assert disk(m.disk, "get", "/home/file") == "hello\n"


@test
def rescue(m):
    """no shell on the disk, so the one in the kernel has to do"""
    m.wait_for("can't start /bin/sh: no such file or directory", 30)
    m.wait_for("\n> ")
    assert "commands:" in m.run("help", prompt="\n> ")
    assert "Welcome" in m.run("cat /home/welcome.txt", prompt="\n> ")
    m.send("panic\r")
    m.wait_for("PANIC")
    m.wait_for("you asked for it")


def run(name, accel, template):
    start = time.time()
    with tempfile.TemporaryDirectory(prefix="blackbold-", ignore_cleanup_errors=True) as folder:
        try:
            image = pathlib.Path(folder) / "disk.img"
            shutil.copy(template, image)
            if name in BEFORE:
                BEFORE[name](image)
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
        build.make_esp()
    folder = tempfile.TemporaryDirectory(prefix="blackbold-")
    template = pathlib.Path(folder.name) / "disk.img"  # not the user's one
    build.make_disk(template, tests=True)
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
