// the memory of one program: the lower half of the address space. the upper half
// is the kernel and the same for everybody

use super::paging::{self, ADDRESS, NO_EXEC, PRESENT, USER, WRITE};
use super::{frames, PAGE};
use crate::cpu;
use abi::Error;
use alloc::vec::Vec;

const PAGE64: u64 = PAGE as u64;
/// nothing below, so that null pointers crash
pub const LOWEST: u64 = 0x1_0000;
pub const HIGHEST: u64 = 0x7FFF_FFFF_0000;
/// map() hands out addresses from here on
const MAPPINGS: u64 = 0x1000_0000_0000;
/// costs nothing until it is used
const STACK: u64 = 256 << 20;

/// addresses that may be used. pages appear when they are touched
struct Area {
    start: u64,
    end: u64,
    flags: u64,
}

pub struct Space {
    root: u64,
    areas: Vec<Area>,
    pub pages: usize,
}

#[derive(PartialEq)]
pub enum Fault {
    Fixed,
    OutOfMemory,
    StackOverflow,
    Forbidden,
}

impl Space {
    pub fn new() -> Result<Space, Error> {
        let root = frames::alloc_zeroed().ok_or(Error::NoMemory)?;
        paging::table(root)[256..].copy_from_slice(&paging::table(paging::kernel_root())[256..]);
        let mut space = Space { root, areas: Vec::new(), pages: 0 };
        space.add(HIGHEST - STACK, STACK, WRITE | NO_EXEC)?;
        Ok(space)
    }

    pub fn activate(&self) {
        if cpu::cr3() & ADDRESS != self.root {
            unsafe { cpu::set_cr3(self.root) };
        }
    }

    /// allow the use of some addresses
    pub fn add(&mut self, start: u64, len: u64, flags: u64) -> Result<(), Error> {
        let end = start.checked_add(len).ok_or(Error::Invalid)?.next_multiple_of(PAGE64);
        if len == 0 || !start.is_multiple_of(PAGE64) || start < LOWEST || end > HIGHEST {
            return Err(Error::Invalid);
        }
        let at = self.areas.partition_point(|a| a.start < start);
        if at > 0 && self.areas[at - 1].end > start || self.areas.get(at).is_some_and(|a| a.start < end) {
            return Err(Error::Invalid);
        }
        self.areas.insert(at, Area { start, end, flags });
        Ok(())
    }

    /// fresh memory at an address of our choice
    pub fn map(&mut self, len: u64) -> Result<u64, Error> {
        if len > (frames::stats().1 * PAGE) as u64 {
            return Err(Error::NoMemory); // more than there is in the whole machine
        }
        let len = len.next_multiple_of(PAGE64);
        // first gap that is large enough, with an empty page in between
        let mut start = MAPPINGS;
        for a in self.areas.iter().filter(|a| a.start >= MAPPINGS) {
            if start + len + PAGE64 <= a.start {
                break;
            }
            start = a.end + PAGE64;
        }
        self.add(start, len, WRITE | NO_EXEC)?;
        Ok(start)
    }

    /// give back a whole mapping, or cut off its end
    pub fn unmap(&mut self, start: u64, len: u64) -> Result<(), Error> {
        let end = start.checked_add(len).ok_or(Error::Invalid)?.next_multiple_of(PAGE64);
        let i = self.areas.iter().position(|a| a.end == end && a.start <= start).ok_or(Error::Invalid)?;
        if !start.is_multiple_of(PAGE64) || start < MAPPINGS || len == 0 {
            return Err(Error::Invalid);
        }
        for addr in (start..end).step_by(PAGE) {
            if let Some(e) = paging::entry(self.root, addr, false).filter(|e| **e & PRESENT != 0) {
                frames::free(*e & ADDRESS, 0);
                *e = 0;
                cpu::invalidate(addr);
                self.pages -= 1;
            }
        }
        if self.areas[i].start == start {
            self.areas.remove(i);
        } else {
            self.areas[i].end = start;
        }
        Ok(())
    }

    /// a page fault at this address, make the page appear if that is all it takes
    pub fn fault(&mut self, addr: u64, write: bool) -> Fault {
        let Some(area) = self.areas.iter().find(|a| (a.start..a.end).contains(&addr)) else {
            // just below the stack? then it was probably too small
            let stack = HIGHEST - STACK;
            return if (stack - (1 << 20)..stack).contains(&addr) {
                Fault::StackOverflow
            } else {
                Fault::Forbidden
            };
        };
        if write && area.flags & WRITE == 0 {
            return Fault::Forbidden;
        }
        let flags = area.flags;
        let Some(e) = paging::entry(self.root, addr, true) else { return Fault::OutOfMemory };
        if *e & PRESENT != 0 {
            return Fault::Forbidden; // it's there, so the access itself is the problem
        }
        let Some(page) = frames::alloc_for_program() else { return Fault::OutOfMemory };
        *e = page | flags | USER | PRESENT;
        self.pages += 1;
        Fault::Fixed
    }

    /// how the kernel sees the memory at this address. `write` checks if the program could write it
    fn see(&mut self, addr: u64, write: bool) -> Result<*mut u8, Error> {
        if !(LOWEST..HIGHEST).contains(&addr) {
            return Err(Error::Invalid);
        }
        loop {
            if let Some(e) = paging::entry(self.root, addr, false).filter(|e| **e & PRESENT != 0) {
                if write && *e & WRITE == 0 {
                    return Err(Error::Invalid);
                }
                return Ok(unsafe { frames::virt(*e & ADDRESS).add((addr % PAGE64) as usize) });
            }
            match self.fault(addr, write) {
                Fault::Fixed => {}
                Fault::OutOfMemory => return Err(Error::NoMemory),
                _ => return Err(Error::Invalid),
            }
        }
    }

    /// go through a range of addresses page by page
    fn pieces(
        &mut self,
        addr: u64,
        len: usize,
        write: bool,
        mut f: impl FnMut(*mut u8, usize, usize),
    ) -> Result<(), Error> {
        let mut at = 0;
        while at < len {
            let here = addr.checked_add(at as u64).ok_or(Error::Invalid)?;
            let n = (PAGE - (here % PAGE64) as usize).min(len - at);
            f(self.see(here, write)?, at, n);
            at += n;
        }
        Ok(())
    }

    /// copy from the program
    pub fn read(&mut self, addr: u64, buf: &mut [u8]) -> Result<(), Error> {
        let to = buf.as_mut_ptr();
        self.pieces(addr, buf.len(), false, |from, at, n| unsafe {
            from.copy_to_nonoverlapping(to.add(at), n)
        })
    }

    /// copy to the program
    pub fn write(&mut self, addr: u64, data: &[u8]) -> Result<(), Error> {
        let from = data.as_ptr();
        self.pieces(addr, data.len(), true, |to, at, n| unsafe { from.add(at).copy_to_nonoverlapping(to, n) })
    }

    /// the same, but also where the program itself may only read
    pub fn load(&mut self, addr: u64, data: &[u8]) -> Result<(), Error> {
        let from = data.as_ptr();
        self.pieces(addr, data.len(), false, |to, at, n| unsafe {
            from.add(at).copy_to_nonoverlapping(to, n)
        })
    }

    pub fn stack_top(&self) -> u64 {
        HIGHEST
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        if cpu::cr3() & ADDRESS == self.root {
            unsafe { cpu::set_cr3(paging::kernel_root()) };
        }
        fn free(table: u64, level: u32) {
            let used = if level == 3 { 256 } else { 512 };
            for e in paging::table(table)[..used].iter().filter(|e| **e & PRESENT != 0) {
                if level > 0 {
                    free(*e & ADDRESS, level - 1);
                } else {
                    frames::free(*e & ADDRESS, 0);
                }
            }
            frames::free(table, 0);
        }
        free(self.root, 3);
    }
}
