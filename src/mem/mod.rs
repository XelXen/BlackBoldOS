// memory: physical pages, page tables, and the heap on top

pub mod frames;
mod heap;
pub mod paging;

use crate::limine;
use alloc::string::String;
use core::fmt::Write;

pub const PAGE: usize = 4096;

fn kind_name(k: u64) -> &'static str {
    match k {
        0 => "usable",
        1 => "reserved",
        2 => "acpi_rec",
        3 => "acpi_nvs",
        4 => "bad",
        5 => "boot_rec",
        6 => "exec_mod",
        7 => "fb",
        8 => "res_map",
        _ => "unknown",
    }
}

pub fn init() {
    let hhdm = limine::HHDM.get().expect("no direct map from bootloader");
    let map = limine::MEMMAP.get().expect("no memmap from bootloader");
    frames::init(hhdm.offset, map.entries());
    paging::init();
}

/// honest mem reporting based on what limine actually gives, and what is left of it
pub fn report() -> String {
    let entries = limine::MEMMAP.get().map_or(&[][..], |m| m.entries());
    let mut out = String::new();
    let _ = writeln!(out, "memmap: {} entries from bootloader", entries.len());
    let mut usable = 0u64;
    for e in entries {
        let _ = writeln!(out, "  {:#014x} len {:#12x} {}", e.base, e.length, kind_name(e.kind));
        if e.kind == 0 {
            usable = usable.saturating_add(e.length);
        }
    }
    let (free, total) = frames::stats();
    let kib = |pages: usize| pages * PAGE / 1024;
    let _ = writeln!(out, "usable total: {} KiB", usable / 1024);
    let _ = writeln!(out, "in use:       {} KiB", kib(total - free));
    let _ = writeln!(out, "free:         {} KiB", kib(free));
    let _ = writeln!(out, "note: only type usable counts, others reserved by fw/bootloader");
    out
}
