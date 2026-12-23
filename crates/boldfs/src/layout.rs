// what is where on the disk. everything is little endian, in 4 KiB blocks:
//
//   0          superblock, written once by format, copy in the last block
//   1          state: was the filesystem unmounted cleanly
//   journal    the last transaction, see store.rs
//   inode map  one bit per inode
//   block map  one bit per block
//   inodes     128 bytes each, number 1 is the root directory
//   data       file contents, directories, pointer blocks

use crate::Error;

pub const BLOCK: usize = 4096;
pub type Block = [u8; BLOCK];

pub(crate) const MAGIC: &[u8; 8] = b"BoldFS01";
pub(crate) const STATE_BLOCK: u32 = 1;
pub(crate) const BITS: u32 = (BLOCK * 8) as u32;

pub(crate) const INODE_SIZE: usize = 128;
pub(crate) const INODES_PER_BLOCK: u32 = (BLOCK / INODE_SIZE) as u32;
pub const ROOT: u32 = 1;

/// pointers in the inode: 12 direct, one single and one double indirect
pub(crate) const DIRECT: usize = 12;
pub(crate) const POINTERS: usize = DIRECT + 2;
pub(crate) const FANOUT: usize = BLOCK / 4;
pub const MAX_FILE: u64 = ((DIRECT + FANOUT + FANOUT * FANOUT) * BLOCK) as u64;

/// smallest disk worth formatting
pub const MIN_BLOCKS: u32 = 128;

pub(crate) fn get16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
pub(crate) fn get32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
pub(crate) fn get64(b: &[u8], at: usize) -> u64 {
    get32(b, at) as u64 | (get32(b, at + 4) as u64) << 32
}
pub(crate) fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn put64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// crc32 like zip and ethernet use. start with 0, feed the result back in to continue
pub(crate) fn crc32(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Super {
    pub blocks: u32,
    pub inodes: u32,
    pub journal: u32,
    pub journal_len: u32,
    pub imap: u32,
    pub bmap: u32,
    pub itable: u32,
    pub data: u32,
    pub id: u64,
    pub created: u64,
    pub label: [u8; 32],
}

impl Super {
    /// decide the layout for a disk of `blocks` blocks
    pub fn plan(blocks: u32) -> Result<Super, Error> {
        if blocks < MIN_BLOCKS {
            return Err(Error::NoSpace);
        }
        // one inode per 16 KiB, in whole blocks of inodes
        let inodes = (blocks / 4).clamp(INODES_PER_BLOCK, 1 << 20).next_multiple_of(INODES_PER_BLOCK);
        let journal = STATE_BLOCK + 1;
        let journal_len = (blocks / 32).clamp(32, crate::store::MAX_TRANSACTION as u32 + 1);
        let imap = journal + journal_len;
        let bmap = imap + inodes.div_ceil(BITS);
        let itable = bmap + blocks.div_ceil(BITS);
        let data = itable + inodes / INODES_PER_BLOCK;
        Ok(Super {
            blocks,
            inodes,
            journal,
            journal_len,
            imap,
            bmap,
            itable,
            data,
            id: 0,
            created: 0,
            label: [0; 32],
        })
    }

    /// block after the last one files may use. the very last one is the superblock copy
    pub fn end(&self) -> u32 {
        self.blocks - 1
    }

    pub fn label(&self) -> &str {
        let len = self.label.iter().position(|&b| b == 0).unwrap_or(32);
        core::str::from_utf8(&self.label[..len]).unwrap_or("?")
    }

    pub(crate) fn encode(&self) -> Block {
        let mut b = [0u8; BLOCK];
        b[..8].copy_from_slice(MAGIC);
        put32(&mut b, 8, BLOCK as u32);
        for (i, v) in self.numbers().into_iter().enumerate() {
            put32(&mut b, 12 + i * 4, v);
        }
        put64(&mut b, 48, self.id);
        put64(&mut b, 56, self.created);
        b[64..96].copy_from_slice(&self.label);
        let crc = crc32(0, &b[..BLOCK - 4]);
        put32(&mut b, BLOCK - 4, crc);
        b
    }

    pub fn decode(b: &Block) -> Result<Super, Error> {
        if &b[..8] != MAGIC {
            return Err(Error::NotBoldFs);
        }
        if get32(b, BLOCK - 4) != crc32(0, &b[..BLOCK - 4]) {
            return Err(Error::Corrupt("superblock checksum"));
        }
        if get32(b, 8) != BLOCK as u32 {
            return Err(Error::Corrupt("block size"));
        }
        // the layout follows from the size alone, so anything else is damage
        let mut s = Super::plan(get32(b, 12))?;
        s.id = get64(b, 48);
        s.created = get64(b, 56);
        s.label.copy_from_slice(&b[64..96]);
        for (i, v) in s.numbers().into_iter().enumerate() {
            if get32(b, 12 + i * 4) != v {
                return Err(Error::Corrupt("superblock layout"));
            }
        }
        Ok(s)
    }

    fn numbers(&self) -> [u32; 8] {
        [
            self.blocks,
            self.inodes,
            self.journal,
            self.journal_len,
            self.imap,
            self.bmap,
            self.itable,
            self.data,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
}

impl Kind {
    pub(crate) fn code(self) -> u8 {
        match self {
            Kind::File => 1,
            Kind::Dir => 2,
        }
    }
    pub(crate) fn from_code(code: u8) -> Option<Kind> {
        match code {
            1 => Some(Kind::File),
            2 => Some(Kind::Dir),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Inode {
    pub kind: Kind,
    pub links: u16,
    pub size: u64,
    pub mtime: u64,
    pub created: u64,
    /// blocks this inode owns, pointer blocks included
    pub blocks: u32,
    pub ptr: [u32; POINTERS],
}

impl Inode {
    pub fn new(kind: Kind, now: u64) -> Inode {
        Inode { kind, links: 1, size: 0, mtime: now, created: now, blocks: 0, ptr: [0; POINTERS] }
    }

    pub fn encode(&self, b: &mut [u8]) {
        b[..INODE_SIZE].fill(0);
        put16(b, 0, self.kind.code() as u16);
        put16(b, 2, self.links);
        put32(b, 4, self.blocks);
        put64(b, 8, self.size);
        put64(b, 16, self.mtime);
        put64(b, 24, self.created);
        for (i, p) in self.ptr.iter().enumerate() {
            put32(b, 32 + i * 4, *p);
        }
    }

    /// None for a free inode
    pub fn decode(b: &[u8]) -> Result<Option<Inode>, Error> {
        let code = get16(b, 0);
        if code == 0 {
            return Ok(None);
        }
        let kind = Kind::from_code(code.min(255) as u8).ok_or(Error::Corrupt("inode kind"))?;
        let mut ptr = [0; POINTERS];
        for (i, p) in ptr.iter_mut().enumerate() {
            *p = get32(b, 32 + i * 4);
        }
        Ok(Some(Inode {
            kind,
            links: get16(b, 2),
            blocks: get32(b, 4),
            size: get64(b, 8),
            mtime: get64(b, 16),
            created: get64(b, 24),
            ptr,
        }))
    }
}
