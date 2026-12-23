#!/usr/bin/env python3
"""Build BlackBoldOS and run it in QEMU.

    python scripts/run.py             in a window
    python scripts/run.py --serial    in this terminal, over the serial line
"""
import argparse, contextlib, json, pathlib, shutil, socket, subprocess, sys, tempfile, threading

import build, vm
from terminal import Terminal


def main():
    p = argparse.ArgumentParser(description="Build BlackBoldOS and run it in QEMU.")
    p.add_argument("--serial", action="store_true", help="use this terminal instead of a window")
    p.add_argument("--accel", help="qemu accelerator, like whpx, kvm or tcg")
    p.add_argument("--memory", type=int, default=512, help="MiB for the machine, default 512")
    p.add_argument("--no-build", action="store_true", help="start what was built last time")
    args = p.parse_args()
    vm.check_free(build.DISK)
    if not args.no_build:
        build.build()

    with tempfile.TemporaryDirectory(prefix="blackbold-", ignore_cleanup_errors=True) as folder:
        # a copy, so that you can build and test while this is running
        esp = shutil.copytree(build.ESP, pathlib.Path(folder) / "esp")
        cmd = vm.command(esp, build.DISK, accel=args.accel, memory=args.memory)
        if args.serial:
            print("'halt' switches it off again, ctrl-] pulls the plug")
            cmd += ["-display", "none"]
        with Terminal() if args.serial else contextlib.nullcontext() as terminal:
            while start(cmd, terminal):
                pass


def start(cmd, terminal):
    """true if the machine wants to be started again. rebooting inside of qemu
    hangs in the firmware with whpx, so it gets a new qemu instead"""
    control, serial = (socket.create_server(("127.0.0.1", 0)) for _ in range(2))
    address = lambda door: "tcp:127.0.0.1:%d" % door.getsockname()[1]
    cmd = cmd + ["-no-reboot", "-qmp", address(control), "-serial", address(serial) if terminal else "none"]
    print("+", subprocess.list2cmdline(cmd), end="\r\n" if terminal else "\n", flush=True)
    again = []

    def watch():
        with contextlib.suppress(OSError):  # that's how it ends
            qmp = control.accept()[0]
            qmp.sendall(b'{"execute": "qmp_capabilities"}\n')
            for line in qmp.makefile():
                event = json.loads(line)
                if event.get("event") == "SHUTDOWN" and event["data"]["reason"] == "guest-reset":
                    again.append(True)

    watcher = threading.Thread(target=watch, daemon=True)
    watcher.start()
    with subprocess.Popen(cmd, cwd=vm.ROOT, stdin=subprocess.DEVNULL) as qemu:
        try:
            if terminal and not terminal.talk(serial, qemu):
                return False
            code = qemu.wait()
        except KeyboardInterrupt:
            return False  # qemu got the ctrl-c too
    if code != 0:
        sys.exit(code)
    watcher.join(2)
    return bool(again)


if __name__ == "__main__":
    main()
