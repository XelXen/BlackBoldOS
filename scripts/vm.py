"""Start BlackBoldOS in QEMU and talk to it. Used by run.py and the tests."""
import codecs, json, os, pathlib, re, shutil, socket, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).resolve().parent.parent


def find_qemu():
    for c in [os.environ.get("QEMU"), "qemu-system-x86_64", r"C:\Program Files\qemu\qemu-system-x86_64.exe"]:
        if c and shutil.which(c):
            return shutil.which(c)
    sys.exit("qemu not found, install it or set QEMU to its path")


def find_ovmf():
    cands = [
        ROOT / "ovmf" / "ovmf-code-x86_64.fd",
        pathlib.Path(find_qemu()).parent / "share" / "edk2-x86_64-code.fd",
        pathlib.Path("/usr/share/qemu/edk2-x86_64-code.fd"),
        pathlib.Path("/usr/share/OVMF/OVMF_CODE_4M.fd"),
        pathlib.Path("/usr/share/OVMF/OVMF_CODE.fd"),
        pathlib.Path("/usr/share/edk2/ovmf/OVMF_CODE.fd"),
        pathlib.Path("/usr/share/edk2/x64/OVMF_CODE.4m.fd"),
        pathlib.Path("/opt/homebrew/share/qemu/edk2-x86_64-code.fd"),
    ]
    for c in cands:
        if c.exists():
            return c
    sys.exit("OVMF firmware not found, tried:\n  " + "\n  ".join(map(str, cands)))


def accelerators():
    """hardware virtualization of this system if there is any, else emulation"""
    best = {"win32": "whpx", "linux": "kvm", "darwin": "hvf"}.get(sys.platform)
    return [best, "tcg"] if best else ["tcg"]


def check_free(disk):
    """two machines on one disk would ruin it, and so would writing to it from here.
    qemu only notices that on other systems"""
    if os.name == "nt" and disk.exists():
        try:
            os.rename(disk, disk)
        except PermissionError:
            sys.exit(f"{disk.name} is in use, switch that machine off first")


def command(esp, disk=None, accel=None, memory=512):
    cmd = [find_qemu(), "-name", "BlackBoldOS", "-M", "q35", "-m", str(memory)]
    for a in [accel] if accel else accelerators():
        cmd += ["-accel", a]
    cmd += ["-drive", f"if=pflash,unit=0,format=raw,file={find_ovmf()},readonly=on"]
    cmd += ["-drive", f"format=raw,file=fat:rw:{esp}"]
    if disk:
        cmd += ["-drive", f"format=raw,file={disk}"]
    return cmd


ESCAPE = re.compile(r"\x1b(\[[0-9;?]*[ -/]*[@-~]|\][^\x07]*\x07|[0-Z\\^-~])")
HALF_AN_ESCAPE = re.compile(r"\x1b(\[[0-9;?]*[ -/]*|\][^\x07]*)?$")


def plain(text):
    """without colors and cursor movements"""
    return ESCAPE.sub("", text).replace("\r", "")


class Timeout(Exception):
    pass


class Machine:
    """a running virtual machine. its serial line and qmp come in over sockets,
    that way nothing gets lost and any number can run at the same time"""

    def __init__(self, disk=None, accel=None, esp=ROOT / "esp", memory=512, extra=()):
        self.dir = tempfile.TemporaryDirectory(prefix="blackbold-")
        own_esp = pathlib.Path(self.dir.name) / "esp"  # the firmware writes into it
        shutil.copytree(esp, own_esp)
        self.disk = disk
        doors = []
        cmd = command(own_esp, disk, accel, memory) + ["-display", "none", *extra]
        for option in ("-serial", "-qmp"):
            door = socket.create_server(("127.0.0.1", 0))
            door.settimeout(20)
            doors.append(door)
            cmd += [option, "tcp:127.0.0.1:%d" % door.getsockname()[1]]
        self.log = open(pathlib.Path(self.dir.name) / "qemu.log", "w+")
        self.process = subprocess.Popen(cmd, stdout=self.log, stderr=self.log, stdin=subprocess.DEVNULL)
        try:
            self.serial, self.qmp = (door.accept()[0] for door in doors)
        except socket.timeout:
            self.log.seek(0)
            raise RuntimeError("qemu did not start:\n" + self.log.read())
        self.lines = self.qmp.makefile("r")
        self.lines.readline()
        self.command("qmp_capabilities")
        self.output = ""  # everything since boot
        self.text = ""  # the same without colors
        self.rest = ""  # the last bytes, as long as they are only half of a color
        self.seen = 0  # wait_for looks only at the text behind this
        # a letter can take several bytes, and they don't have to arrive together
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.kill()

    def command(self, name, **arguments):
        self.qmp.sendall(json.dumps({"execute": name, "arguments": arguments}).encode() + b"\n")
        while True:
            answer = json.loads(self.lines.readline())
            if "event" not in answer:
                if "error" in answer:
                    raise RuntimeError(answer["error"])
                return answer["return"]

    def receive(self, seconds):
        """read what arrives within this time, stop at the first piece"""
        self.serial.settimeout(max(seconds, 0.001))
        try:
            data = self.serial.recv(65536)
        except (socket.timeout, BlockingIOError):
            return False
        except ConnectionError:
            data = b""
        if not data:
            time.sleep(min(seconds, 0.05))  # switched off
            return False
        data = self.decoder.decode(data)
        self.output += data
        data = self.rest + data
        half = HALF_AN_ESCAPE.search(data)
        cut = half.start() if half else len(data)
        self.text += plain(data[:cut])
        self.rest = data[cut:]
        return True

    def wait_for(self, text, timeout=10):
        """wait until `text` shows up after what was waited for before. gives
        everything in between"""
        end = time.time() + timeout
        start = look = self.seen
        while True:
            at = self.text.find(text, look)
            if at >= 0:
                self.seen = at + len(text)
                return self.text[start : self.seen]
            if time.time() > end:
                raise Timeout(f"waited {timeout} s for {text!r}, got only:\n{self.text[start:][-3000:]}")
            look = max(start, len(self.text) - len(text))
            self.receive(min(0.2, end - time.time()))

    def send(self, text):
        self.serial.sendall(text.encode() if isinstance(text, str) else text)

    def run(self, line, prompt="/home> ", timeout=10):
        """type a command, give what it printed"""
        self.send(line + "\r")
        self.wait_for("\n", timeout)
        out = self.wait_for(prompt, timeout)
        return out[: -len(prompt)]

    def keys(self, *names):
        """press keys on the ps/2 keyboard, like "a", "ret" or "shift-pgup" """
        for name in names:
            keys = [{"type": "qcode", "data": k} for k in name.split("-")]
            self.command("send-key", keys=keys, **{"hold-time": 20})
            time.sleep(0.04)

    def screenshot(self, path):
        self.command("screendump", filename=str(path), format="png")

    def exited(self, timeout=10):
        try:
            self.process.wait(timeout)
            return True
        except subprocess.TimeoutExpired:
            return False

    def kill_machine(self):
        """pull the plug"""
        self.process.kill()
        self.process.wait()

    def kill(self):
        self.kill_machine()
        self.serial.close()
        self.qmp.close()
        self.log.close()
        try:
            self.dir.cleanup()
        except OSError:
            pass
