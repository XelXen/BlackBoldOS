// the firmware's description of the machine: interrupt controllers, and how to
// switch it off

use crate::cpu::{inw, outb, outl, outw};
use crate::lock::Lock;
use crate::mem::paging;
use crate::{limine, time};
use alloc::vec::Vec;

#[derive(Default)]
pub struct Machine {
    /// (address, first interrupt number)
    pub ioapics: Vec<(u32, u32)>,
    /// old irq number -> (interrupt number, flags), where they differ
    pub overrides: Vec<(u8, u32, u16)>,
    pm1: [u16; 2],
    smi: u16,
    enable: u8,
    sleep: Option<[u16; 2]>,
    /// (address space, address, value)
    reset: Option<(u8, u64, u8)>,
}

static MACHINE: Lock<Machine> = Lock::new(Machine {
    ioapics: Vec::new(),
    overrides: Vec::new(),
    pm1: [0; 2],
    smi: 0,
    enable: 0,
    sleep: None,
    reset: None,
});

struct Table(&'static [u8]);

impl Table {
    fn at(phys: u64) -> Table {
        let head = Table(unsafe { core::slice::from_raw_parts(paging::view(phys, 36), 36) });
        let len = (head.u32(4) as usize).clamp(36, 16 << 20);
        Table(unsafe { core::slice::from_raw_parts(paging::view(phys, len as u64), len) })
    }
    fn bytes<const N: usize>(&self, at: usize) -> [u8; N] {
        self.0.get(at..at + N).map_or([0; N], |b| b.try_into().unwrap())
    }
    fn u8(&self, at: usize) -> u8 {
        self.bytes::<1>(at)[0]
    }
    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.bytes(at))
    }
    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes(at))
    }
    fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.bytes(at))
    }
}

pub fn init() {
    let Some(rsdp) = limine::RSDP.get() else {
        println!("acpi: no tables from bootloader");
        return;
    };
    let mut machine = MACHINE.lock();
    let rsdp = Table(unsafe { core::slice::from_raw_parts(rsdp.address, 36) });
    // the newer root table has 64-bit pointers
    let (root, width) = if rsdp.u8(15) >= 2 { (rsdp.u64(24), 8) } else { (rsdp.u32(16) as u64, 4) };
    let root = Table::at(root);
    for at in (36..root.0.len()).step_by(width) {
        let table = Table::at(if width == 8 { root.u64(at) } else { root.u32(at) as u64 });
        match &table.0[..4] {
            b"APIC" => interrupts(&table, &mut machine),
            b"FACP" => power(&table, &mut machine),
            _ => {}
        }
    }
}

fn interrupts(t: &Table, machine: &mut Machine) {
    let mut at = 44;
    while at + 2 <= t.0.len() {
        match t.u8(at) {
            1 => machine.ioapics.push((t.u32(at + 4), t.u32(at + 8))),
            2 => machine.overrides.push((t.u8(at + 3), t.u32(at + 4), t.u16(at + 8))),
            _ => {}
        }
        at += t.u8(at + 1).max(2) as usize;
    }
}

fn power(t: &Table, machine: &mut Machine) {
    machine.pm1 = [t.u32(64) as u16, t.u32(68) as u16];
    machine.smi = t.u32(48) as u16;
    machine.enable = t.u8(52);
    if t.u32(112) & 1 << 10 != 0 {
        machine.reset = Some((t.u8(116), t.u64(120), t.u8(128)));
    }
    // the value for "off" hides in the bytecode of the DSDT, as a package named _S5_
    let dsdt = if t.0.len() >= 148 && t.u64(140) != 0 { t.u64(140) } else { t.u32(40) as u64 };
    let dsdt = Table::at(dsdt);
    let Some(name) = dsdt.0.windows(5).position(|w| w == b"_S5_\x12") else { return };
    // package length (1 to 4 bytes), number of elements, then the values
    let mut at = name + 5;
    at += (dsdt.u8(at) >> 6) as usize + 2;
    let mut values = [0; 2];
    for v in &mut values {
        if dsdt.u8(at) == 0x0A {
            at += 1; // "a byte follows", left out for 0 and 1
        }
        *v = dsdt.u8(at) as u16;
        at += 1;
    }
    machine.sleep = Some(values);
}

pub fn with<R>(f: impl FnOnce(&Machine) -> R) -> R {
    f(&MACHINE.lock())
}

/// comes back only if it didn't work
pub fn power_off() {
    let m = MACHINE.lock();
    let Some(sleep) = m.sleep else { return };
    unsafe {
        if m.smi != 0 && m.enable != 0 && inw(m.pm1[0]) & 1 == 0 {
            outb(m.smi, m.enable);
            time::spin_ms(100);
        }
        for (port, kind) in m.pm1.into_iter().zip(sleep) {
            if port != 0 {
                outw(port, kind << 10 | 1 << 13);
            }
        }
    }
    time::spin_ms(500);
}

pub fn reboot() -> ! {
    unsafe {
        match MACHINE.lock().reset {
            Some((0, addr, value)) => paging::map_device(addr, 1).write_volatile(value),
            Some((1, port, value)) => outb(port as u16, value),
            Some((2, addr, value)) => {
                // pci config space of a device on bus 0
                let (device, function, register) = (addr >> 32 & 31, addr >> 16 & 7, addr & 0xFC);
                outl(0xCF8, (1 << 31 | device << 11 | function << 8 | register) as u32);
                outb(0xCFC + (addr & 3) as u16, value);
            }
            _ => {}
        }
        time::spin_ms(100);
        // the ps/2 controller can pull the reset line too
        outb(0x64, 0xFE);
        time::spin_ms(100);
        // last resort: an exception without anyone to handle it
        core::arch::asm!("lidt [{}]", "int3", in(reg) &[0u64; 2]);
    }
    crate::cpu::stop()
}
