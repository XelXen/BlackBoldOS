// directory blocks: a chain of records that always fills the block exactly.
//
//   inode u32 (0 = unused), record length u16, name length u8, kind u8, name
//
// records are 4 byte aligned. removing one gives its space to the one before.

use crate::layout::*;
use crate::Error;

const HEAD: usize = 8;
pub const MAX_NAME: usize = 255;

pub struct Record<'a> {
    pub at: usize,
    pub len: usize,
    pub ino: u32,
    pub kind: Option<Kind>,
    pub name: &'a [u8],
}

impl Record<'_> {
    /// bytes this record really needs
    fn used(&self) -> usize {
        if self.ino == 0 {
            0
        } else {
            needed(self.name.len())
        }
    }
}

fn needed(name_len: usize) -> usize {
    (HEAD + name_len).next_multiple_of(4)
}

pub struct Records<'a> {
    block: &'a Block,
    at: usize,
}

pub fn records(block: &Block) -> Records<'_> {
    Records { block, at: 0 }
}

impl<'a> Iterator for Records<'a> {
    type Item = Result<Record<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= BLOCK {
            return None;
        }
        let (b, at) = (self.block, self.at);
        let bad = Some(Err(Error::Corrupt("directory record")));
        if at + HEAD > BLOCK {
            self.at = BLOCK;
            return bad;
        }
        let len = get16(b, at + 4) as usize;
        let name_len = b[at + 6] as usize;
        if len < HEAD || !len.is_multiple_of(4) || at + len > BLOCK || HEAD + name_len > len {
            self.at = BLOCK;
            return bad;
        }
        self.at += len;
        let name = &b[at + HEAD..at + HEAD + name_len];
        Some(Ok(Record { at, len, ino: get32(b, at), kind: Kind::from_code(b[at + 7]), name }))
    }
}

fn put(b: &mut Block, at: usize, len: usize, ino: u32, kind: Kind, name: &[u8]) {
    put32(b, at, ino);
    put16(b, at + 4, len as u16);
    b[at + 6] = name.len() as u8;
    b[at + 7] = kind.code();
    b[at + HEAD..at + HEAD + name.len()].copy_from_slice(name);
}

/// turn a zeroed block into an empty directory block
pub fn clear(b: &mut Block) {
    put16(b, 4, BLOCK as u16);
}

pub fn find(b: &Block, name: &str) -> Result<Option<(usize, u32, Kind)>, Error> {
    for r in records(b) {
        let r = r?;
        if r.ino != 0 && r.name == name.as_bytes() {
            let kind = r.kind.ok_or(Error::Corrupt("directory entry kind"))?;
            return Ok(Some((r.at, r.ino, kind)));
        }
    }
    Ok(None)
}

/// a record with enough slack for a name of this length
pub fn gap(b: &Block, name_len: usize) -> Result<Option<usize>, Error> {
    for r in records(b) {
        let r = r?;
        if r.len - r.used() >= needed(name_len) {
            return Ok(Some(r.at));
        }
    }
    Ok(None)
}

/// put an entry into the slack of the record at `at`, found by gap()
pub fn insert(b: &mut Block, at: usize, name: &str, ino: u32, kind: Kind) {
    let len = get16(b, at + 4) as usize;
    let used = if get32(b, at) == 0 { 0 } else { needed(b[at + 6] as usize) };
    if used > 0 {
        put16(b, at + 4, used as u16);
    }
    put(b, at + used, len - used, ino, kind, name.as_bytes());
}

pub fn remove(b: &mut Block, at: usize) -> Result<(), Error> {
    let mut before = None;
    for r in records(b) {
        let r = r?;
        if r.at == at {
            let len = r.len;
            match before {
                Some((prev, prev_len)) => put16(b, prev, (prev_len + len) as u16),
                None => put32(b, at, 0),
            }
            return Ok(());
        }
        before = Some((r.at + 4, r.len));
    }
    Err(Error::Corrupt("directory entry vanished"))
}

/// point an existing entry somewhere else
pub fn retarget(b: &mut Block, at: usize, ino: u32, kind: Kind) {
    put32(b, at, ino);
    b[at + 7] = kind.code();
}

pub fn valid_name(name: &str) -> Result<(), Error> {
    if name.is_empty() || name == "." || name == ".." || name.bytes().any(|b| b == b'/' || b == 0) {
        return Err(Error::BadName);
    }
    if name.len() > MAX_NAME {
        return Err(Error::NameTooLong);
    }
    Ok(())
}
