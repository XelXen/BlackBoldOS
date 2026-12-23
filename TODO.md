# TODO / known issues (v0.2 done)

Done from the v0.1 list: base revision 6, `uptime` with a calibrated TSC, framebuffer (and a whole terminal in it), ACPI power off and reboot, no more slow typing over serial.

Next ideas (not promised):
- try it on real hardware. needs USB or a PS/2 port, and most machines have NVMe by now
- the disk driver could use interrupts, so that others can run while it works
- `edit`: more languages than crisp and sh, soft wrap
- shell: variables, `$(...)`, `if` and loops. until then: write it in crisp
- a clipboard that programs share
- networking (virtio-net or e1000) would be the next big thing

Known issues:
- reboot under WHPX hangs in the firmware, `run.py` works around it
- QEMU's `-serial stdio` drops keys on windows, `run.py --serial` works around it
- after a power cut the last second can be missing. `sync` makes sure, and `edit` does that when it saves
- no real HW tested
