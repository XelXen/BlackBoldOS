// gets a program from a file into memory

use crate::mem::paging::{NO_EXEC, WRITE};
use crate::mem::space::Space;
use crate::mem::PAGE;
use abi::Error;

/// returns the address of its first instruction
pub fn load(space: &mut Space, file: &[u8]) -> Result<u64, Error> {
    let bad = Error::NotAProgram;
    let u16_at =
        |at: usize| file.get(at..at + 2).map(|b| u16::from_le_bytes(b.try_into().unwrap())).ok_or(bad);
    let u32_at =
        |at: usize| file.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(bad);
    let u64_at =
        |at: usize| file.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).ok_or(bad);

    // 64-bit, little endian, fixed address, x86-64
    if file.get(..6) != Some(b"\x7FELF\x02\x01") || u16_at(16)? != 2 || u16_at(18)? != 0x3E {
        return Err(bad);
    }
    let (list, size, count) = (u64_at(32)? as usize, u16_at(54)? as usize, u16_at(56)? as usize);
    if size < 56 || list > file.len() {
        return Err(bad);
    }
    for i in 0..count {
        let at = list + i * size;
        let kind = u32_at(at)?;
        let flags = u32_at(at + 4)?;
        let [offset, addr, _, in_file, in_memory] = {
            let mut v = [0; 5];
            for (i, v) in v.iter_mut().enumerate() {
                *v = u64_at(at + 8 + i * 8)?;
            }
            v
        };
        if kind != 1 || in_memory == 0 {
            continue; // nothing to load
        }
        let end = offset.checked_add(in_file).ok_or(bad)?;
        let data = file.get(offset as usize..end as usize).ok_or(bad)?;
        if in_file > in_memory {
            return Err(bad);
        }
        let mut access = 0;
        if flags & 1 == 0 {
            access |= NO_EXEC;
        }
        if flags & 2 != 0 {
            access |= WRITE;
        }
        // it can begin in the middle of a page
        let before = addr % PAGE as u64;
        let len = in_memory.checked_add(before).ok_or(bad)?;
        space.add(addr - before, len, access).map_err(|_| bad)?;
        space.load(addr, data)?;
    }
    u64_at(24)
}
