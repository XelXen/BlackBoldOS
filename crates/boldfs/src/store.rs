// block cache with a journal underneath.
//
// a transaction is every metadata block changed since the last commit. commit:
//
//   1. write file data to its place, flush
//   2. write the changed metadata blocks to the journal with a checksum, flush
//   3. write the same blocks to their real places
//
// power can go at any point. before 2 is complete the checksum does not match
// and the old state stands. after it, mounting replays the journal and the new
// state stands. there is never anything in between.
//
// the journal holds one transaction. the flush in 1 also settles step 3 of the
// previous one, so its journal copy is not needed anymore once we overwrite it.

use crate::layout::*;
use crate::{Device, Error};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

const JOURNAL_MAGIC: &[u8; 8] = b"BoldJrnl";
const HEADER: usize = 24;
/// block numbers that fit into the journal header
pub const MAX_TRANSACTION: usize = (BLOCK - HEADER) / 4;
/// blocks kept in memory, 4 MiB
const CACHE_BLOCKS: usize = 1024;
/// longest run read or written in one go
const RUN: usize = 32;

#[derive(Clone, Copy, PartialEq)]
pub enum Use {
    Clean,
    /// dirty file contents, may be written any time
    Data,
    /// dirty metadata, must wait for the commit
    Meta,
}

struct Slot {
    bytes: Box<Block>,
    state: Use,
    used: u64,
}

pub struct Store<D> {
    pub dev: D,
    slots: BTreeMap<u32, Slot>,
    clock: u64,
    meta: usize,
    data: usize,
    journal: u32,
    journal_len: u32,
    /// journal blocks to keep free for the operation that comes next
    headroom: usize,
    seq: u64,
}

impl<D: Device> Store<D> {
    pub fn new(dev: D, sb: &Super) -> Store<D> {
        Store {
            dev,
            slots: BTreeMap::new(),
            clock: 0,
            meta: 0,
            data: 0,
            journal: sb.journal,
            journal_len: sb.journal_len,
            // two directories with pointer blocks, their inodes, the inode map, and
            // on a big fragmented disk a different piece of the block map per block
            headroom: 16 + ((sb.itable - sb.bmap) as usize).min(256),
            seq: 0,
        }
    }

    pub fn dirty(&self) -> bool {
        self.meta + self.data > 0
    }

    /// true when the next operation might not fit into the journal anymore
    pub fn crowded(&self) -> bool {
        self.meta + self.headroom >= self.journal_len as usize - 1
    }

    pub fn with<R>(&mut self, block: u32, f: impl FnOnce(&Block) -> R) -> Result<R, Error> {
        self.load(block, 1)?;
        let slot = self.slots.get(&block).ok_or(Error::Io)?;
        Ok(f(&slot.bytes))
    }

    pub fn with_mut<R>(
        &mut self,
        block: u32,
        state: Use,
        f: impl FnOnce(&mut Block) -> R,
    ) -> Result<R, Error> {
        self.load(block, 1)?;
        self.mark(block, state);
        let slot = self.slots.get_mut(&block).ok_or(Error::Io)?;
        Ok(f(&mut slot.bytes))
    }

    /// start a block over as zeros, without reading what was there
    pub fn zero(&mut self, block: u32, state: Use) -> Result<(), Error> {
        self.forget(block);
        self.make_room()?;
        self.insert(block, Box::new([0; BLOCK]));
        self.mark(block, state);
        Ok(())
    }

    /// drop a block that was freed. its changes must not reach the disk
    pub fn forget(&mut self, block: u32) {
        self.mark(block, Use::Clean);
        self.slots.remove(&block);
    }

    /// bring a block into the cache, and up to `ahead` following ones while at it
    pub fn load(&mut self, block: u32, ahead: usize) -> Result<(), Error> {
        self.clock += 1;
        if let Some(slot) = self.slots.get_mut(&block) {
            slot.used = self.clock;
            return Ok(());
        }
        self.make_room()?;
        let limit = (self.dev.blocks().saturating_sub(block) as usize).min(ahead.clamp(1, RUN));
        let count = (1..limit).find(|&i| self.slots.contains_key(&(block + i as u32))).unwrap_or(limit);
        if count <= 1 {
            let mut bytes = Box::new([0; BLOCK]);
            self.dev.read(block, &mut bytes[..])?;
            self.insert(block, bytes);
            return Ok(());
        }
        let mut run = vec![0u8; count * BLOCK];
        self.dev.read(block, &mut run)?;
        for (i, part) in run.chunks_exact(BLOCK).enumerate() {
            let mut bytes = Box::new([0; BLOCK]);
            bytes.copy_from_slice(part);
            self.insert(block + i as u32, bytes);
        }
        Ok(())
    }

    fn insert(&mut self, block: u32, bytes: Box<Block>) {
        self.slots.insert(block, Slot { bytes, state: Use::Clean, used: self.clock });
    }

    fn mark(&mut self, block: u32, state: Use) {
        let Some(slot) = self.slots.get_mut(&block) else { return };
        match slot.state {
            Use::Meta => self.meta -= 1,
            Use::Data => self.data -= 1,
            Use::Clean => {}
        }
        match state {
            Use::Meta => self.meta += 1,
            Use::Data => self.data += 1,
            Use::Clean => {}
        }
        slot.state = state;
    }

    /// throw out the blocks that were not used for the longest time
    fn make_room(&mut self) -> Result<(), Error> {
        if self.slots.len() < CACHE_BLOCKS {
            return Ok(());
        }
        if self.slots.len() - self.meta - self.data < CACHE_BLOCKS / 4 {
            self.write_back(Use::Data)?;
        }
        let mut old: Vec<(u64, u32)> =
            self.slots.iter().filter(|(_, s)| s.state == Use::Clean).map(|(b, s)| (s.used, *b)).collect();
        old.sort_unstable();
        for (_, block) in old.into_iter().take(CACHE_BLOCKS / 4) {
            self.slots.remove(&block);
        }
        Ok(())
    }

    /// write all blocks of one kind to their places, neighbours together
    fn write_back(&mut self, state: Use) -> Result<(), Error> {
        let blocks: Vec<u32> = self.slots.iter().filter(|(_, s)| s.state == state).map(|(b, _)| *b).collect();
        for run in blocks.chunk_by(|a, b| a + 1 == *b).flat_map(|run| run.chunks(RUN)) {
            if let [block] = run {
                self.dev.write(*block, &self.slots[block].bytes[..])?;
            } else {
                let bytes: Vec<u8> = run.iter().flat_map(|b| self.slots[b].bytes.iter().copied()).collect();
                self.dev.write(run[0], &bytes)?;
            }
        }
        for block in blocks {
            self.mark(block, Use::Clean);
        }
        Ok(())
    }

    pub fn commit(&mut self) -> Result<(), Error> {
        if !self.dirty() {
            return Ok(());
        }
        self.write_back(Use::Data)?;
        self.dev.flush()?;
        if self.meta > 0 {
            self.write_journal()?;
            self.dev.flush()?;
            self.write_back(Use::Meta)?;
        }
        Ok(())
    }

    fn write_journal(&mut self) -> Result<(), Error> {
        let blocks: Vec<u32> =
            self.slots.iter().filter(|(_, s)| s.state == Use::Meta).map(|(b, _)| *b).collect();
        if blocks.len() >= self.journal_len as usize {
            return Err(Error::Corrupt("transaction larger than the journal"));
        }
        self.seq += 1;
        let mut bytes = Vec::with_capacity((blocks.len() + 1) * BLOCK);
        bytes.resize(BLOCK, 0);
        bytes[..8].copy_from_slice(JOURNAL_MAGIC);
        put64(&mut bytes, 8, self.seq);
        put32(&mut bytes, 16, blocks.len() as u32);
        for (i, block) in blocks.iter().enumerate() {
            put32(&mut bytes, HEADER + i * 4, *block);
            bytes.extend_from_slice(&self.slots[block].bytes[..]);
        }
        let crc = crc32(0, &bytes);
        put32(&mut bytes, 20, crc);
        for (i, run) in bytes.chunks(RUN * BLOCK).enumerate() {
            self.dev.write(self.journal + (i * RUN) as u32, run)?;
        }
        Ok(())
    }

    /// finish the last transaction if it was committed. doing it twice is harmless,
    /// so there is no need to remember whether it already reached its places.
    /// gives the number of blocks written
    pub fn replay(&mut self) -> Result<usize, Error> {
        let mut head = vec![0u8; BLOCK];
        self.dev.read(self.journal, &mut head)?;
        let count = get32(&head, 16) as usize;
        if &head[..8] != JOURNAL_MAGIC || count >= self.journal_len as usize {
            return Ok(0);
        }
        self.seq = get64(&head, 8);
        let mut bytes = vec![0u8; count * BLOCK];
        for (i, run) in bytes.chunks_mut(RUN * BLOCK).enumerate() {
            self.dev.read(self.journal + 1 + (i * RUN) as u32, run)?;
        }
        let want = get32(&head, 20);
        put32(&mut head, 20, 0);
        if crc32(crc32(0, &head), &bytes) != want {
            return Ok(0); // cut off while writing it, so it never happened
        }
        for (i, content) in bytes.chunks_exact(BLOCK).enumerate() {
            let block = get32(&head, HEADER + i * 4);
            if block <= STATE_BLOCK || block >= self.dev.blocks() {
                return Err(Error::Corrupt("journal points outside the disk"));
            }
            self.dev.write(block, content)?;
        }
        self.dev.flush()?;
        Ok(count)
    }
}
