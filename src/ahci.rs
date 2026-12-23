// sata disks. one command at a time, and we wait for it: simple, and fast enough
// with a cache on top

use crate::mem::{frames, paging, PAGE};
use crate::{pci, time};
use alloc::string::String;
use alloc::vec::Vec;

pub const SECTOR: usize = 512;

// registers of the controller
const CONTROL: usize = 0x04;
const PORTS: usize = 0x0C;
const CAPABILITIES2: usize = 0x24;
const HANDOFF: usize = 0x28;

// registers of a port
const LIST: usize = 0x00;
const RECEIVED: usize = 0x08;
const INTERRUPTS: usize = 0x10;
const INTERRUPTS_ON: usize = 0x14;
const COMMAND: usize = 0x18;
const TASK: usize = 0x20;
const SIGNATURE: usize = 0x24;
const LINK: usize = 0x28;
const ERRORS: usize = 0x30;
const ISSUE: usize = 0x38;

const START: u32 = 1 << 0;
const RECEIVE: u32 = 1 << 4;
const RECEIVING: u32 = 1 << 14;
const RUNNING: u32 = 1 << 15;

const BUSY: u32 = 0x80;
const WANTS_DATA: u32 = 0x08;
const FAILED: u32 = 0x01;

const IDENTIFY: u8 = 0xEC;
const READ: u8 = 0x25;
const WRITE: u8 = 0x35;
const FLUSH: u8 = 0xEA;

/// one page per disk: command list, received answers, and the one command table
const RECEIVED_AT: usize = 1024;
const TABLE_AT: usize = 2048;
const PIECES_AT: usize = TABLE_AT + 0x80;
/// memory pieces per command, each at most a page
const PIECES: usize = (PAGE - PIECES_AT) / 16;

#[derive(Debug)]
pub struct Broken;

pub struct Disk {
    port: *mut u8,
    page: u64,
    pub sectors: u64,
    pub model: String,
}

fn wait_until(ms: u64, done: impl Fn() -> bool) -> Result<(), Broken> {
    let end = time::now() + ms * 1_000_000;
    while !done() {
        if time::now() > end {
            return Err(Broken);
        }
        core::hint::spin_loop();
    }
    Ok(())
}

pub fn disks() -> Vec<Disk> {
    let mut found = Vec::new();
    for device in pci::devices() {
        if device.class != [0x01, 0x06, 0x01] {
            continue;
        }
        device.enable();
        let registers = paging::map_device(device.area(5), 0x1100);
        let read = |reg| unsafe { (registers.add(reg) as *const u32).read_volatile() };
        let write = |reg, value| unsafe { (registers.add(reg) as *mut u32).write_volatile(value) };
        if read(CAPABILITIES2) & 1 != 0 {
            // the firmware may still think that it owns the disks
            write(HANDOFF, read(HANDOFF) | 2);
            let _ = wait_until(1000, || read(HANDOFF) & 1 == 0);
        }
        write(CONTROL, 1 << 31); // ahci mode, no interrupts
        for n in (0..32).filter(|n| read(PORTS) & 1 << n != 0) {
            let port = unsafe { registers.add(0x100 + n * 0x80) };
            if let Some(disk) = Disk::new(port) {
                log!("disk {}: {}, {} MiB", found.len(), disk.model, disk.sectors / 2048);
                found.push(disk);
            }
        }
    }
    found
}

impl Disk {
    fn read_reg(&self, reg: usize) -> u32 {
        unsafe { (self.port.add(reg) as *const u32).read_volatile() }
    }

    fn write_reg(&self, reg: usize, value: u32) {
        unsafe { (self.port.add(reg) as *mut u32).write_volatile(value) }
    }

    fn new(port: *mut u8) -> Option<Disk> {
        let mut disk = Disk { port, page: 0, sectors: 0, model: String::new() };
        if disk.read_reg(LINK) & 15 != 3 {
            return None; // nothing connected
        }
        disk.page = frames::alloc_zeroed()?;
        if disk.start().is_err() {
            println!("disk: does not react");
            return None;
        }
        if disk.read_reg(SIGNATURE) != 0x101 {
            return None; // a cd drive for example
        }
        let mut about = alloc::vec![0u8; SECTOR];
        disk.run(IDENTIFY, 0, 0, about.as_mut_ptr(), SECTOR).ok()?;
        let word = |i: usize| u16::from_le_bytes([about[2 * i], about[2 * i + 1]]);
        disk.sectors = (0..4).map(|i| (word(100 + i) as u64) << (16 * i)).sum();
        // text comes with every two letters swapped
        let model: Vec<u8> = (27..47).flat_map(|i| word(i).to_be_bytes()).collect();
        disk.model = String::from_utf8_lossy(&model).trim().into();
        Some(disk)
    }

    /// (re)start the engine that works through our commands
    fn start(&self) -> Result<(), Broken> {
        self.write_reg(COMMAND, self.read_reg(COMMAND) & !START);
        wait_until(500, || self.read_reg(COMMAND) & RUNNING == 0)?;
        self.write_reg(COMMAND, self.read_reg(COMMAND) & !RECEIVE);
        wait_until(500, || self.read_reg(COMMAND) & RECEIVING == 0)?;
        for (reg, addr) in [(LIST, self.page), (RECEIVED, self.page + RECEIVED_AT as u64)] {
            self.write_reg(reg, addr as u32);
            self.write_reg(reg + 4, (addr >> 32) as u32);
        }
        self.write_reg(INTERRUPTS_ON, 0);
        self.write_reg(ERRORS, u32::MAX);
        self.write_reg(INTERRUPTS, u32::MAX);
        self.write_reg(COMMAND, self.read_reg(COMMAND) | RECEIVE);
        wait_until(5000, || self.read_reg(TASK) & (BUSY | WANTS_DATA) == 0)?;
        self.write_reg(COMMAND, self.read_reg(COMMAND) | START);
        Ok(())
    }

    /// one command with its data, `len` bytes that the disk reads or writes itself
    fn run(&self, command: u8, sector: u64, count: u16, data: *mut u8, len: usize) -> Result<(), Broken> {
        let page = frames::virt(self.page);
        let mut pieces = 0;
        let mut at = 0;
        while at < len {
            // contiguous for us does not have to mean contiguous for the disk
            let addr = data as u64 + at as u64;
            let n = (PAGE - addr as usize % PAGE).min(len - at);
            let phys = paging::translate(addr).ok_or(Broken)?;
            let piece = [phys as u32, (phys >> 32) as u32, 0, n as u32 - 1];
            unsafe { (page.add(PIECES_AT) as *mut [u32; 4]).add(pieces).write_volatile(piece) };
            pieces += 1;
            at += n;
        }
        let s = sector.to_le_bytes();
        let c = count.to_le_bytes();
        let fis = [
            0x27, 0x80, command, 0, s[0], s[1], s[2], 0x40, s[3], s[4], s[5], 0, c[0], c[1], 0, 0, 0, 0, 0, 0,
        ];
        let table = self.page + TABLE_AT as u64;
        let write = if command == WRITE { 1 << 6 } else { 0 };
        let head = [5 | write | (pieces as u32) << 16, 0, table as u32, (table >> 32) as u32];
        unsafe {
            (page.add(TABLE_AT) as *mut [u8; 20]).write_volatile(fis);
            (page as *mut [u32; 4]).write_volatile(head);
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.write_reg(ISSUE, 1);
        // a disk that has to spin up first can take its time
        let failed = || self.read_reg(TASK) & FAILED != 0;
        let waited = wait_until(30_000, || self.read_reg(ISSUE) & 1 == 0 || failed());
        if waited.is_err() || failed() {
            log!("disk: command {command:#x} at sector {sector} failed, status {:#x}", self.read_reg(TASK));
            self.start()?;
            return Err(Broken);
        }
        Ok(())
    }

    fn transfer(&self, command: u8, sector: u64, data: *mut u8, len: usize) -> Result<(), Broken> {
        assert!(len.is_multiple_of(SECTOR) && (data as usize).is_multiple_of(2));
        // one page less than there are pieces, the data may start in the middle of a page
        let most = (PIECES - 1) * PAGE;
        for at in (0..len).step_by(most) {
            let n = most.min(len - at);
            let data = unsafe { data.add(at) };
            self.run(command, sector + (at / SECTOR) as u64, (n / SECTOR) as u16, data, n)?;
        }
        Ok(())
    }

    pub fn read(&self, sector: u64, buf: &mut [u8]) -> Result<(), Broken> {
        if buf.as_ptr() as usize % 2 == 1 {
            // the disk can't write to odd addresses
            let mut even = alloc::vec![0u8; buf.len()];
            self.transfer(READ, sector, even.as_mut_ptr(), even.len())?;
            buf.copy_from_slice(&even);
            return Ok(());
        }
        self.transfer(READ, sector, buf.as_mut_ptr(), buf.len())
    }

    pub fn write(&self, sector: u64, buf: &[u8]) -> Result<(), Broken> {
        if buf.as_ptr() as usize % 2 == 1 {
            return self.write(sector, &Vec::from(buf));
        }
        self.transfer(WRITE, sector, buf.as_ptr() as *mut u8, buf.len())
    }

    /// everything written so far is safe after this
    pub fn flush(&self) -> Result<(), Broken> {
        self.run(FLUSH, 0, 0, core::ptr::null_mut(), 0)
    }
}
