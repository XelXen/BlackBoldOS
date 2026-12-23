#!/usr/bin/env python3
"""Build BlackBoldOS and run it in QEMU.

    python scripts/run.py             in a window
    python scripts/run.py --serial    in this terminal, over the serial line
"""
import argparse, json, socket, subprocess, sys, threading

import build, vm


def main():
    p = argparse.ArgumentParser(description="Build BlackBoldOS and run it in QEMU.")
    p.add_argument("--serial", action="store_true", help="use this terminal instead of a window")
    p.add_argument("--accel", help="qemu accelerator, like whpx, kvm or tcg")
    p.add_argument("--memory", type=int, default=512, help="MiB for the machine, default 512")
    p.add_argument("--no-build", action="store_true", help="start what was built last time")
    args = p.parse_args()
    if not args.no_build:
        build.build()

    cmd = vm.command(vm.ROOT / "esp", build.DISK, accel=args.accel, memory=args.memory)
    if args.serial:
        cmd += ["-display", "none", "-chardev", "stdio,id=serial,signal=off", "-serial", "chardev:serial"]
        print("'halt' switches it off again")
    else:
        cmd += ["-serial", "none"]
    while start(cmd):
        pass


def start(cmd):
    """true if the machine wants to be started again. rebooting inside of qemu
    hangs in the firmware with whpx, so it gets a new qemu instead"""
    door = socket.create_server(("127.0.0.1", 0))
    cmd = cmd + ["-no-reboot", "-qmp", "tcp:127.0.0.1:%d" % door.getsockname()[1]]
    print("+", subprocess.list2cmdline(cmd), flush=True)
    again = []

    def watch():
        qmp = door.accept()[0]
        qmp.sendall(b'{"execute": "qmp_capabilities"}\n')
        for line in qmp.makefile():
            event = json.loads(line)
            if event.get("event") == "SHUTDOWN" and event["data"]["reason"] == "guest-reset":
                again.append(True)

    watcher = threading.Thread(target=watch, daemon=True)
    watcher.start()
    try:
        code = subprocess.call(cmd, cwd=vm.ROOT)
    except KeyboardInterrupt:
        return False
    if code != 0:
        sys.exit(code)
    watcher.join(2)
    return bool(again)


if __name__ == "__main__":
    main()
