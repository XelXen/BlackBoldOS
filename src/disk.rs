// finds the disk with our files on it, and keeps it mounted

use crate::ahci::{self, Broken, SECTOR};
use crate::lock::Lock;
use crate::time;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use boldfs::{Device, Error, Fs, BLOCK};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

const SECTORS: u64 = (BLOCK / SECTOR) as u64;
/// changes reach the disk after this long at the latest
const COMMIT_AFTER: u64 = 1_000_000_000;

/// a whole disk or one of its partitions
pub struct Part {
    disk: Rc<ahci::Disk>,
    start: u64,
    sectors: u64,
}

fn io(_: Broken) -> Error {
    Error::Io
}

impl Part {
    fn sector(&self, block: u32, len: usize) -> Result<u64, Error> {
        let first = block as u64 * SECTORS;
        if first + (len / SECTOR) as u64 > self.sectors {
            Err(Error::Io)
        } else {
            Ok(self.start + first)
        }
    }
}

impl Device for Part {
    fn blocks(&self) -> u32 {
        (self.sectors / SECTORS).min(u32::MAX as u64) as u32
    }
    fn read(&mut self, block: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.disk.read(self.sector(block, buf.len())?, buf).map_err(io)
    }
    fn write(&mut self, block: u32, buf: &[u8]) -> Result<(), Error> {
        self.disk.write(self.sector(block, buf.len())?, buf).map_err(io)
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.disk.flush().map_err(io)
    }
}

/// (first sector, sectors) of each partition, in the usual gpt format
fn partitions(disk: &ahci::Disk) -> Vec<(u64, u64)> {
    let mut found = Vec::new();
    let mut head = vec![0u8; SECTOR];
    if disk.read(1, &mut head).is_err() || &head[..8] != b"EFI PART" {
        return found;
    }
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let u64_at = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let (list, count, size) = (u64_at(&head, 72), u32_at(&head, 80).min(256), u32_at(&head, 84) as usize);
    if !(128..=SECTOR).contains(&size) {
        return found;
    }
    let mut table = vec![0u8; (count as usize * size).next_multiple_of(SECTOR)];
    if disk.read(list, &mut table).is_err() {
        return found;
    }
    for entry in table.chunks_exact(size) {
        let (first, last) = (u64_at(entry, 32), u64_at(entry, 40));
        if entry[..16] != [0; 16] && first <= last && last < disk.sectors {
            found.push((first, last - first + 1));
        }
    }
    found
}

static FS: Lock<Option<Fs<Part>>> = Lock::new(None);
/// time of the first change that is not on the disk yet, 0 if there is none
static CHANGED: AtomicU64 = AtomicU64::new(0);

/// mount the first BoldFS there is
pub fn init() -> bool {
    for disk in ahci::disks().into_iter().map(Rc::new) {
        let whole = (0, disk.sectors);
        for (start, sectors) in core::iter::once(whole).chain(partitions(&disk)) {
            match Fs::mount(Part { disk: disk.clone(), start, sectors }) {
                Ok(mut fs) => {
                    fs.set_time(time::unix_ms());
                    let mib = |blocks: u32| blocks as usize * BLOCK / (1024 * 1024);
                    let usage = fs.usage();
                    println!(
                        "disk ok, {} \"{}\", {} of {} MiB free",
                        disk.model,
                        fs.info().label(),
                        mib(usage.free_blocks),
                        mib(usage.blocks)
                    );
                    if let (false, blocks) = fs.recovery() {
                        println!(
                            "disk: was not shut down properly, {blocks} blocks restored from the journal"
                        );
                    }
                    *FS.lock() = Some(fs);
                    return true;
                }
                Err(Error::NotBoldFs) => {}
                Err(e) => println!("disk: {} can't be used: {e}", disk.model),
            }
        }
    }
    false
}

/// do something with the filesystem
pub fn with<R>(f: impl FnOnce(&mut Fs<Part>) -> Result<R, Error>) -> Result<R, Error> {
    let mut fs = FS.lock();
    let fs = fs.as_mut().ok_or(Error::Io)?;
    fs.set_time(time::unix_ms());
    let result = f(fs);
    if fs.dirty() {
        let _ = CHANGED.compare_exchange(0, time::now().max(1), Relaxed, Relaxed);
    }
    result
}

pub fn commit() -> Result<(), Error> {
    CHANGED.store(0, Relaxed);
    with(|fs| fs.commit())
}

/// called regularly, writes changes that have waited long enough
pub fn refresh() {
    let changed = CHANGED.load(Relaxed);
    if changed != 0 && time::now() - changed > COMMIT_AFTER {
        if let Err(e) = commit() {
            log!("disk: could not write changes: {e}");
        }
    }
}

/// before switching off
pub fn close() {
    if let Some(fs) = &mut *FS.lock() {
        if let Err(e) = fs.close_down() {
            println!("disk: could not write everything: {e}");
        }
    }
}

pub fn describe() -> String {
    let mut out = String::new();
    if let Some(fs) = &mut *FS.lock() {
        let u = fs.usage();
        let label = String::from(fs.info().label());
        let disk = fs.device();
        out = format!(
            "{} \"{label}\", {} KiB free of {} KiB, {} files free of {}\n",
            disk.disk.model,
            u.free_blocks as usize * BLOCK / 1024,
            u.blocks as usize * BLOCK / 1024,
            u.free_inodes,
            u.inodes
        );
    }
    out
}
