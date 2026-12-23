// what is plugged in? the old way to ask, two ports for everything

use crate::cpu::{inl, outl};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy)]
pub struct Device {
    /// bus, device and function in the bits where the address port wants them
    at: u32,
    pub vendor: u16,
    pub id: u16,
    /// class, subclass, programming interface
    pub class: [u8; 3],
}

fn read(at: u32, reg: u32) -> u32 {
    unsafe {
        outl(0xCF8, 1 << 31 | at | reg & 0xFC);
        inl(0xCFC)
    }
}

pub fn devices() -> Vec<Device> {
    let mut found = Vec::new();
    let mut buses = alloc::vec![0u32];
    let mut next = 0;
    while next < buses.len() {
        let bus = buses[next];
        next += 1;
        for slot in 0..32 {
            let mut functions = 1;
            let mut f = 0;
            while f < functions {
                let at = bus << 16 | slot << 11 | f << 8;
                f += 1;
                let id = read(at, 0);
                if id as u16 == 0xFFFF {
                    continue;
                }
                let header = read(at, 0x0C) >> 16 & 0xFF;
                if header & 0x80 != 0 {
                    functions = 8;
                }
                if header & 0x7F == 1 {
                    // a bridge, there's another bus behind it
                    let behind = read(at, 0x18) >> 8 & 0xFF;
                    if !buses.contains(&behind) {
                        buses.push(behind);
                    }
                }
                let [_, interface, subclass, class] = read(at, 0x08).to_le_bytes();
                let class = [class, subclass, interface];
                found.push(Device { at, vendor: id as u16, id: (id >> 16) as u16, class });
            }
        }
    }
    found
}

pub fn describe() -> String {
    let line = |d: &Device| {
        let [class, subclass, _] = d.class;
        let what = match (class, subclass) {
            (0x01, 0x06) => "sata controller",
            (0x01, 0x08) => "nvme disk",
            (0x01, _) => "storage",
            (0x02, _) => "network",
            (0x03, _) => "graphics",
            (0x04, _) => "sound",
            (0x06, 0x00) => "host bridge",
            (0x06, 0x01) => "isa bridge",
            (0x06, 0x04) => "pci bridge",
            (0x0C, 0x03) => "usb controller",
            (0x0C, 0x05) => "smbus",
            _ => "something else",
        };
        let (bus, slot, function) = (d.at >> 16, d.at >> 11 & 31, d.at >> 8 & 7);
        format!("{bus:02x}:{slot:02x}.{function} {:04x}:{:04x} {what}\n", d.vendor, d.id)
    };
    devices().iter().map(line).collect()
}

impl Device {
    /// physical address of one of the up to six register areas
    pub fn area(&self, n: u32) -> u64 {
        let low = read(self.at, 0x10 + n * 4);
        let high = if low & 0b110 == 0b100 { read(self.at, 0x14 + n * 4) } else { 0 };
        (high as u64) << 32 | (low & !15) as u64
    }

    /// let it answer to memory accesses and do its own
    pub fn enable(&self) {
        let command = read(self.at, 0x04) & 0xFFFF;
        unsafe {
            outl(0xCF8, 1 << 31 | self.at | 0x04);
            outl(0xCFC, command | 0b110);
        }
    }
}
