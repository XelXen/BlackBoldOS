"""Makes the terminal that we run in the terminal of a machine: every key goes there
as it is, ctrl-c too, and what comes back goes to the screen.

qemu can do that itself (-serial stdio), but on windows it only knows ascii and
throws away what comes in faster than the machine takes it."""
import codecs, os, sys, threading

PLUG = b"\x1d"  # ctrl-]
# back to the normal screen, with a cursor, without clicks and colors. for when nobody else can
LEAVE = "\x1b[?1049l\x1b[?2004l\x1b[?1000l\x1b[?1006l\x1b[?25h\x1b[m"


def raw_unix():
    import termios, tty

    before = termios.tcgetattr(0)
    tty.setraw(0)
    return lambda: os.read(0, 4096), lambda: termios.tcsetattr(0, termios.TCSADRAIN, before)


def raw_windows():
    import ctypes, msvcrt
    from ctypes import byref, wintypes

    LINES, ECHO, CTRL_C, SEQUENCES = 2, 4, 1, 0x200  # for the input
    COLORS, LATE_WRAP = 4, 8  # for the output
    kernel = ctypes.WinDLL("kernel32")
    kernel.ReadConsoleW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    before = []
    for fd, on, off in (0, SEQUENCES, LINES | ECHO | CTRL_C), (1, COLORS | LATE_WRAP, 0):
        handle, mode = wintypes.HANDLE(msvcrt.get_osfhandle(fd)), wintypes.DWORD()
        if kernel.GetConsoleMode(handle, byref(mode)):
            before.append((handle, mode.value))
            kernel.SetConsoleMode(handle, mode.value & ~off | on)
    keyboard = wintypes.HANDLE(msvcrt.get_osfhandle(0))
    decoder = codecs.getincrementaldecoder("utf-16-le")()

    def read():
        while True:
            letters, count = ctypes.create_string_buffer(8192), wintypes.DWORD()
            if not kernel.ReadConsoleW(keyboard, letters, 4096, byref(count), None):
                return b""
            if text := decoder.decode(letters.raw[: 2 * count.value]):
                return text.encode("utf-8", "replace")

    return read, lambda: [kernel.SetConsoleMode(handle, mode) for handle, mode in before]


class Terminal:
    """with Terminal() as t: t.talk(door, qemu)"""

    def __enter__(self):
        self.read, self.restore = lambda: os.read(0, 4096), lambda: None
        if sys.stdin.isatty():
            self.read, self.restore = raw_windows() if os.name == "nt" else raw_unix()
        sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="")
        self.machine = self.qemu = None
        threading.Thread(target=self.keys, daemon=True).start()
        return self

    def __exit__(self, *_):
        self.restore()

    def keys(self):
        """only one of these, even if the machine is started again: it can't be stopped"""
        while data := self.read():
            if PLUG in data and self.qemu:
                self.pulled = True
                self.qemu.kill()
            elif self.machine:
                try:
                    self.machine.sendall(data)
                except OSError:
                    pass  # just switched off

    def talk(self, door, qemu):
        """until the machine is switched off. false if somebody pulled the plug.
        door: the socket that qemu connects its serial line to"""
        self.qemu, self.pulled = qemu, False
        door.settimeout(0.1)
        while qemu.poll() is None and not self.machine:
            try:
                self.machine = door.accept()[0]
            except TimeoutError:
                pass
        decoder = codecs.getincrementaldecoder("utf-8")("replace")
        try:
            while self.machine and (data := self.machine.recv(65536)):
                print(decoder.decode(data), end="", flush=True)
        except OSError:
            pass
        self.machine = self.qemu = None
        if self.pulled:
            print(LEAVE, end="\r\n", flush=True)
        return not self.pulled
