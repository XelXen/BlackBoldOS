// files and directories on top of the store. every public operation that
// changes something is atomic: after a crash it happened completely or not at
// all. only the contents of large writes may be cut short.

use crate::dir;
use crate::layout::*;
use crate::store::{Store, Use};
use crate::{Device, Error};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// writes are split into pieces of this size, each its own transaction
const PIECE: usize = 1 << 20;
/// blocks to read at once when a file is read front to back
const AHEAD: usize = 32;

const STATE_MAGIC: &[u8; 8] = b"BoldStat";

pub struct Fs<D> {
    pub(crate) store: Store<D>,
    pub(crate) sb: Super,
    now: u64,
    pub(crate) free_blocks: u32,
    pub(crate) free_inodes: u32,
    next_block: u32,
    /// freed since the last commit. handing them out again before it would
    /// overwrite blocks that a crash still brings back
    freed: BTreeSet<u32>,
    /// inodes in use by the kernel. deleted ones stay until the last close
    pub(crate) open: BTreeMap<u32, u32>,
    replayed: usize,
    was_clean: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub ino: u32,
    pub kind: Kind,
    pub size: u64,
    pub links: u16,
    pub blocks: u32,
    pub mtime: u64,
    pub created: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub ino: u32,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    pub blocks: u32,
    pub free_blocks: u32,
    pub inodes: u32,
    pub free_inodes: u32,
}

/// write an empty filesystem. everything that was on the disk is gone after this
pub fn format<D: Device>(dev: &mut D, label: &str, id: u64, now: u64) -> Result<Super, Error> {
    let mut sb = Super::plan(dev.blocks())?;
    sb.id = id;
    sb.created = now;
    let label = &label.as_bytes()[..label.len().min(sb.label.len())];
    sb.label[..label.len()].copy_from_slice(label);

    // superblock last, so that a half finished format is not mistaken for a disk
    let zeros = vec![0u8; 32 * BLOCK];
    let mut at = 0;
    while at < sb.data {
        let n = (sb.data - at).min(32);
        dev.write(at, &zeros[..n as usize * BLOCK])?;
        at += n;
    }
    dev.flush()?;

    let mut map = vec![0u8; (sb.itable - sb.bmap) as usize * BLOCK];
    let past_end = map.len() as u32 * 8;
    for n in (0..sb.data).chain(sb.end()..past_end) {
        map[n as usize / 8] |= 1 << (n % 8);
    }
    dev.write(sb.bmap, &map)?;

    let mut map = vec![0u8; (sb.bmap - sb.imap) as usize * BLOCK];
    let past_end = map.len() as u32 * 8;
    for n in (0..=ROOT).chain(sb.inodes..past_end) {
        map[n as usize / 8] |= 1 << (n % 8);
    }
    dev.write(sb.imap, &map)?;

    let mut table = vec![0u8; BLOCK];
    Inode::new(Kind::Dir, now).encode(&mut table[ROOT as usize * INODE_SIZE..]);
    dev.write(sb.itable, &table)?;
    dev.write(STATE_BLOCK, &state(true))?;
    dev.write(sb.end(), &sb.encode())?;
    dev.flush()?;
    dev.write(0, &sb.encode())?;
    dev.flush()?;
    Ok(sb)
}

fn state(clean: bool) -> Block {
    let mut b = [0; BLOCK];
    b[..8].copy_from_slice(STATE_MAGIC);
    put32(&mut b, 8, clean as u32);
    b
}

/// absolute path without . and .. and double slashes. `base` must be absolute
pub fn normalize(base: &str, path: &str) -> String {
    let start = if path.starts_with('/') { "" } else { base };
    let mut parts: Vec<&str> = Vec::new();
    for part in start.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut out = String::from("/");
    out.push_str(&parts.join("/"));
    out
}

/// "/a/b/c" -> ("/a/b", "c")
fn split(path: &str) -> Result<(&str, &str), Error> {
    let path = path.trim_end_matches('/');
    let (parent, name) = path.rsplit_once('/').ok_or(Error::Root)?;
    dir::valid_name(name)?;
    Ok((parent, name))
}

/// which pointer leads to file block `index`, and the steps down from there
fn route(index: u32) -> Result<(usize, [usize; 2], usize), Error> {
    let i = index as usize;
    if i < DIRECT {
        return Ok((i, [0, 0], 0));
    }
    let i = i - DIRECT;
    if i < FANOUT {
        return Ok((DIRECT, [i, 0], 1));
    }
    let i = i - FANOUT;
    if i < FANOUT * FANOUT {
        return Ok((DIRECT + 1, [i / FANOUT, i % FANOUT], 2));
    }
    Err(Error::TooBig)
}

impl<D: Device> Fs<D> {
    pub fn mount(mut dev: D) -> Result<Fs<D>, Error> {
        let mut first = [0u8; BLOCK];
        dev.read(0, &mut first)?;
        let sb = match Super::decode(&first) {
            // damaged but clearly ours, so the copy at the end may be trusted
            Err(Error::Corrupt(_)) => {
                let last = dev.blocks() - 1;
                dev.read(last, &mut first)?;
                let sb = Super::decode(&first)?;
                dev.write(0, &first)?;
                sb
            }
            other => other?,
        };
        if sb.blocks > dev.blocks() {
            return Err(Error::Corrupt("disk is smaller than its filesystem"));
        }
        let mut store = Store::new(dev, &sb);
        let replayed = store.replay()?;
        let was_clean = store.with(STATE_BLOCK, |b| &b[..8] == STATE_MAGIC && get32(b, 8) == 1)?;
        let mut fs = Fs {
            store,
            sb,
            now: 0,
            free_blocks: 0,
            free_inodes: 0,
            next_block: sb.data,
            freed: BTreeSet::new(),
            open: BTreeMap::new(),
            replayed: if was_clean { 0 } else { replayed },
            was_clean,
        };
        fs.free_blocks = fs.count_free(sb.bmap, sb.itable)?;
        fs.free_inodes = fs.count_free(sb.imap, sb.bmap)?;
        if !was_clean {
            fs.drop_orphans()?;
        }
        fs.set_state(false)?;
        Ok(fs)
    }

    /// commit everything and leave a note that nothing needs repair next time
    pub fn unmount(mut self) -> Result<D, Error> {
        self.close_down()?;
        Ok(self.store.dev)
    }

    /// like unmount, for a kernel that is about to switch off
    pub fn close_down(&mut self) -> Result<(), Error> {
        self.commit()?;
        self.store.dev.flush()?;
        self.set_state(true)
    }

    fn set_state(&mut self, clean: bool) -> Result<(), Error> {
        self.store.forget(STATE_BLOCK);
        self.store.dev.write(STATE_BLOCK, &state(clean))?;
        self.store.dev.flush()
    }

    pub fn info(&self) -> &Super {
        &self.sb
    }

    pub fn device(&mut self) -> &mut D {
        &mut self.store.dev
    }

    /// was it shut down properly, and if not, how many blocks the journal restored
    pub fn recovery(&self) -> (bool, usize) {
        (self.was_clean, self.replayed)
    }

    /// clock for timestamps, in milliseconds since 1970
    pub fn set_time(&mut self, now: u64) {
        self.now = now;
    }

    pub fn usage(&self) -> Usage {
        Usage {
            blocks: self.sb.end() - self.sb.data,
            free_blocks: self.free_blocks + self.freed.len() as u32,
            inodes: self.sb.inodes - 1,
            free_inodes: self.free_inodes,
        }
    }

    /// changes that a power cut would lose
    pub fn dirty(&self) -> bool {
        self.store.dirty()
    }

    /// make everything done so far permanent
    pub fn commit(&mut self) -> Result<(), Error> {
        self.store.commit()?;
        self.free_blocks += self.freed.len() as u32;
        self.freed.clear();
        Ok(())
    }

    /// before an operation: make sure blocks freed earlier are really available
    fn begin(&mut self) -> Result<(), Error> {
        if self.store.crowded()
            || (self.free_blocks < PIECE as u32 / BLOCK as u32 + 8 && !self.freed.is_empty())
        {
            self.commit()?;
        }
        Ok(())
    }

    // ---- looking things up ----

    pub fn lookup(&mut self, path: &str) -> Result<u32, Error> {
        let mut ino = ROOT;
        for name in path.split('/').filter(|p| !p.is_empty()) {
            ino = self.find_entry(ino, name)?.ok_or(Error::NotFound)?.1;
        }
        Ok(ino)
    }

    fn parent<'a>(&mut self, path: &'a str) -> Result<(u32, &'a str), Error> {
        let (parent, name) = split(path)?;
        let ino = self.lookup(parent)?;
        if self.inode(ino)?.kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        Ok((ino, name))
    }

    pub fn stat(&mut self, ino: u32) -> Result<Stat, Error> {
        let n = self.inode(ino)?;
        Ok(Stat {
            ino,
            kind: n.kind,
            size: n.size,
            links: n.links,
            blocks: n.blocks,
            mtime: n.mtime,
            created: n.created,
        })
    }

    /// entries of a directory starting at `pos`, 0 at first. the second value is
    /// where to go on, None at the end
    pub fn list(&mut self, ino: u32, pos: u64) -> Result<(Vec<Entry>, Option<u64>), Error> {
        let node = self.inode(ino)?;
        if node.kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        if pos >= node.size {
            return Ok((Vec::new(), None));
        }
        let index = (pos / BLOCK as u64) as u32;
        let block = self.dir_block(&node, index)?;
        let entries = self.store.with(block, |b| {
            let mut out = Vec::new();
            for r in dir::records(b) {
                let r = r?;
                if let (true, Some(kind)) = (r.ino != 0, r.kind) {
                    out.push(Entry { name: String::from_utf8_lossy(r.name).into_owned(), ino: r.ino, kind });
                }
            }
            Ok::<_, Error>(out)
        })??;
        let next = (index as u64 + 1) * BLOCK as u64;
        Ok((entries, (next < node.size).then_some(next)))
    }

    pub fn read_dir(&mut self, path: &str) -> Result<Vec<Entry>, Error> {
        let ino = self.lookup(path)?;
        let (mut all, mut next) = self.list(ino, 0)?;
        while let Some(pos) = next {
            let (more, after) = self.list(ino, pos)?;
            all.extend(more);
            next = after;
        }
        Ok(all)
    }

    /// reads until the buffer is full or the file ends
    pub fn read(&mut self, ino: u32, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let node = self.inode(ino)?;
        if node.kind != Kind::File {
            return Err(Error::IsDir);
        }
        let len = (node.size.saturating_sub(offset)).min(buf.len() as u64) as usize;
        let mut done = 0;
        while done < len {
            let pos = offset + done as u64;
            let (index, at) = ((pos / BLOCK as u64) as u32, (pos % BLOCK as u64) as usize);
            let n = (BLOCK - at).min(len - done);
            let part = &mut buf[done..done + n];
            match self.find_block(&node, index)? {
                0 => part.fill(0),
                block => {
                    // files are mostly in one piece, so fetch the rest of the request along
                    let more = (len - done).div_ceil(BLOCK).min(AHEAD);
                    self.store.load(block, more)?;
                    self.store.with(block, |b| part.copy_from_slice(&b[at..at + n]))?;
                }
            }
            done += n;
        }
        Ok(len)
    }

    // ---- changing things ----

    pub fn create(&mut self, path: &str) -> Result<u32, Error> {
        self.create_node(path, Kind::File)
    }

    pub fn mkdir(&mut self, path: &str) -> Result<u32, Error> {
        self.create_node(path, Kind::Dir)
    }

    fn create_node(&mut self, path: &str, kind: Kind) -> Result<u32, Error> {
        self.begin()?;
        if path.trim_end_matches('/').is_empty() {
            return Err(Error::Exists);
        }
        let (dir, name) = self.parent(path)?;
        if self.find_entry(dir, name)?.is_some() {
            return Err(Error::Exists);
        }
        self.room_for_entry()?;
        let ino = self.find_free(self.sb.imap, 1, self.sb.inodes)?.ok_or(Error::NoSpace)?;
        self.set_bit(self.sb.imap, ino, true)?;
        self.free_inodes -= 1;
        self.put_inode(ino, &Inode::new(kind, self.now))?;
        self.add_entry(dir, name, ino, kind)?;
        Ok(ino)
    }

    pub fn unlink(&mut self, path: &str) -> Result<(), Error> {
        self.begin()?;
        let (dir, name) = self.parent(path)?;
        let (_, ino, kind) = self.find_entry(dir, name)?.ok_or(Error::NotFound)?;
        if kind == Kind::Dir {
            return Err(Error::IsDir);
        }
        self.remove_entry(dir, name)?;
        self.drop_link(ino)
    }

    pub fn rmdir(&mut self, path: &str) -> Result<(), Error> {
        self.begin()?;
        let (dir, name) = self.parent(path)?;
        let (_, ino, kind) = self.find_entry(dir, name)?.ok_or(Error::NotFound)?;
        if kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        self.must_be_empty(ino)?;
        self.remove_entry(dir, name)?;
        self.drop_link(ino)
    }

    /// second name for a file
    pub fn link(&mut self, old: &str, new: &str) -> Result<(), Error> {
        self.begin()?;
        let ino = self.lookup(old)?;
        let mut node = self.inode(ino)?;
        if node.kind == Kind::Dir {
            return Err(Error::IsDir);
        }
        let (dir, name) = self.parent(new)?;
        if self.find_entry(dir, name)?.is_some() {
            return Err(Error::Exists);
        }
        self.room_for_entry()?;
        node.links = node.links.checked_add(1).ok_or(Error::TooBig)?;
        self.put_inode(ino, &node)?;
        self.add_entry(dir, name, ino, Kind::File)
    }

    /// move, replacing an existing file. this is what makes safe saving possible:
    /// write a new file next to the old one, then rename it over
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        self.begin()?;
        let (from, to) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
        let (from_dir, from_name) = self.parent(from)?;
        let (_, ino, kind) = self.find_entry(from_dir, from_name)?.ok_or(Error::NotFound)?;
        if from == to {
            return Ok(());
        }
        if to.strip_prefix(from).is_some_and(|rest| rest.starts_with('/')) {
            return Err(Error::IntoItself);
        }
        let (to_dir, to_name) = self.parent(to)?;
        match self.find_entry(to_dir, to_name)? {
            None => {
                self.room_for_entry()?;
                self.add_entry(to_dir, to_name, ino, kind)?;
            }
            Some((_, old, _)) if old == ino => return Ok(()), // two names of one file
            Some((block, old, old_kind)) => {
                match (kind, old_kind) {
                    (Kind::File, Kind::Dir) => return Err(Error::IsDir),
                    (Kind::Dir, Kind::File) => return Err(Error::NotDir),
                    (Kind::Dir, Kind::Dir) => self.must_be_empty(old)?,
                    (Kind::File, Kind::File) => {}
                }
                self.store.with_mut(block, Use::Meta, |b| match dir::find(b, to_name) {
                    Ok(Some((at, _, _))) => dir::retarget(b, at, ino, kind),
                    _ => unreachable!("entry was just found"),
                })?;
                self.touch(to_dir)?;
                self.drop_link(old)?;
            }
        }
        self.remove_entry(from_dir, from_name)
    }

    /// gives the number of bytes written, less than asked only when the disk is full
    pub fn write(&mut self, ino: u32, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let mut done = 0;
        while done < data.len() {
            let piece = &data[done..data.len().min(done + PIECE)];
            self.begin()?;
            match self.write_piece(ino, offset + done as u64, piece) {
                Ok(n) => {
                    done += n;
                    if n < piece.len() {
                        break;
                    }
                }
                Err(_) if done > 0 => break,
                Err(e) => return Err(e),
            }
        }
        Ok(done)
    }

    fn write_piece(&mut self, ino: u32, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let mut node = self.inode(ino)?;
        if node.kind != Kind::File {
            return Err(Error::IsDir);
        }
        if offset > node.size {
            self.clear_tail(&node)?;
        }
        let mut done = 0;
        let mut failed = None;
        while done < data.len() {
            let pos = offset + done as u64;
            if pos >= MAX_FILE {
                failed = Some(Error::TooBig);
                break;
            }
            let at = (pos % BLOCK as u64) as usize;
            let n = (BLOCK - at).min(data.len() - done);
            let block = match self.ensure_block(&mut node, (pos / BLOCK as u64) as u32, Use::Data) {
                Ok(block) => block,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            };
            if n == BLOCK {
                self.store.zero(block, Use::Data)?; // all of it is replaced, no need to read it
            }
            self.store
                .with_mut(block, Use::Data, |b| b[at..at + n].copy_from_slice(&data[done..done + n]))?;
            done += n;
        }
        if done > 0 {
            node.size = node.size.max(offset + done as u64);
            node.mtime = self.now;
        }
        if failed.is_some() {
            // pointer blocks that were meant for data which found no room
            let keep = node.size.div_ceil(BLOCK as u64) as usize;
            self.cut(&mut node, keep)?;
        }
        self.put_inode(ino, &node)?;
        match failed {
            Some(e) if done == 0 => Err(e),
            _ => Ok(done),
        }
    }

    /// cut a file short, or grow it with zeros that take no space
    pub fn truncate(&mut self, ino: u32, size: u64) -> Result<(), Error> {
        self.begin()?;
        let mut node = self.inode(ino)?;
        if node.kind != Kind::File {
            return Err(Error::IsDir);
        }
        if size > MAX_FILE {
            return Err(Error::TooBig);
        }
        let shorter = size < node.size;
        if shorter {
            self.cut(&mut node, size.div_ceil(BLOCK as u64) as usize)?;
        } else {
            self.clear_tail(&node)?;
        }
        node.size = size;
        node.mtime = self.now;
        self.put_inode(ino, &node)?;
        // the rest of the last block gets written over when the file grows again.
        // until the cut is permanent, a power cut would bring those bytes back
        if shorter && !size.is_multiple_of(BLOCK as u64) {
            self.commit()
        } else {
            Ok(())
        }
    }

    /// the last block may hold leftovers past the end of the file, from before it
    /// was cut or from an append that a power cut undid. they turn into contents
    /// when the file grows over them, so blank them first
    fn clear_tail(&mut self, node: &Inode) -> Result<(), Error> {
        let tail = (node.size % BLOCK as u64) as usize;
        if tail != 0 {
            let block = self.find_block(node, (node.size / BLOCK as u64) as u32)?;
            if block != 0 {
                self.store.with_mut(block, Use::Data, |b| b[tail..].fill(0))?;
            }
        }
        Ok(())
    }

    /// keep an inode alive while a program uses it
    pub fn open(&mut self, ino: u32) {
        *self.open.entry(ino).or_insert(0) += 1;
    }

    pub fn close(&mut self, ino: u32) -> Result<(), Error> {
        let Some(count) = self.open.get_mut(&ino) else { return Ok(()) };
        *count -= 1;
        if *count == 0 {
            self.open.remove(&ino);
            if self.inode(ino)?.links == 0 {
                self.begin()?;
                self.free_inode(ino)?;
            }
        }
        Ok(())
    }

    // ---- directories ----

    /// (block it is in, inode, kind)
    fn find_entry(&mut self, dir: u32, name: &str) -> Result<Option<(u32, u32, Kind)>, Error> {
        let node = self.inode(dir)?;
        if node.kind != Kind::Dir {
            return Err(Error::NotDir);
        }
        for index in 0..(node.size / BLOCK as u64) as u32 {
            let block = self.dir_block(&node, index)?;
            if let Some((_, ino, kind)) = self.store.with(block, |b| dir::find(b, name))?? {
                return Ok(Some((block, ino, kind)));
            }
        }
        Ok(None)
    }

    pub(crate) fn dir_block(&mut self, node: &Inode, index: u32) -> Result<u32, Error> {
        match self.find_block(node, index)? {
            0 => Err(Error::Corrupt("hole in a directory")),
            block => Ok(block),
        }
    }

    /// a new entry can need a directory block and pointer blocks to reach it.
    /// checked up front, because giving up halfway would leave a mess
    fn room_for_entry(&mut self) -> Result<(), Error> {
        if self.free_blocks < 3 {
            Err(Error::NoSpace)
        } else {
            Ok(())
        }
    }

    fn add_entry(&mut self, dir: u32, name: &str, ino: u32, kind: Kind) -> Result<(), Error> {
        let mut node = self.inode(dir)?;
        let count = (node.size / BLOCK as u64) as u32;
        node.mtime = self.now;
        for index in 0..count {
            let block = self.dir_block(&node, index)?;
            if let Some(at) = self.store.with(block, |b| dir::gap(b, name.len()))?? {
                self.store.with_mut(block, Use::Meta, |b| dir::insert(b, at, name, ino, kind))?;
                return self.put_inode(dir, &node);
            }
        }
        let block = self.ensure_block(&mut node, count, Use::Meta)?;
        self.store.with_mut(block, Use::Meta, |b| {
            dir::clear(b);
            dir::insert(b, 0, name, ino, kind);
        })?;
        node.size += BLOCK as u64;
        self.put_inode(dir, &node)
    }

    fn remove_entry(&mut self, dir: u32, name: &str) -> Result<(), Error> {
        let (block, ..) = self.find_entry(dir, name)?.ok_or(Error::NotFound)?;
        self.store.with_mut(block, Use::Meta, |b| match dir::find(b, name)? {
            Some((at, _, _)) => dir::remove(b, at),
            None => Err(Error::NotFound),
        })??;
        self.touch(dir)
    }

    fn must_be_empty(&mut self, dir: u32) -> Result<(), Error> {
        let mut next = Some(0);
        while let Some(pos) = next {
            let (entries, after) = self.list(dir, pos)?;
            if !entries.is_empty() {
                return Err(Error::NotEmpty);
            }
            next = after;
        }
        Ok(())
    }

    fn touch(&mut self, ino: u32) -> Result<(), Error> {
        let mut node = self.inode(ino)?;
        node.mtime = self.now;
        self.put_inode(ino, &node)
    }

    // ---- inodes ----

    pub(crate) fn inode(&mut self, ino: u32) -> Result<Inode, Error> {
        self.raw_inode(ino)?.ok_or(Error::Corrupt("entry points to a free inode"))
    }

    pub(crate) fn raw_inode(&mut self, ino: u32) -> Result<Option<Inode>, Error> {
        if ino == 0 || ino >= self.sb.inodes {
            return Err(Error::Corrupt("inode number out of range"));
        }
        let (block, at) = self.inode_place(ino);
        self.store.with(block, |b| Inode::decode(&b[at..at + INODE_SIZE]))?
    }

    fn put_inode(&mut self, ino: u32, node: &Inode) -> Result<(), Error> {
        let (block, at) = self.inode_place(ino);
        self.store.with_mut(block, Use::Meta, |b| node.encode(&mut b[at..at + INODE_SIZE]))
    }

    fn inode_place(&self, ino: u32) -> (u32, usize) {
        (self.sb.itable + ino / INODES_PER_BLOCK, (ino % INODES_PER_BLOCK) as usize * INODE_SIZE)
    }

    fn drop_link(&mut self, ino: u32) -> Result<(), Error> {
        let mut node = self.inode(ino)?;
        node.links = node.links.saturating_sub(1);
        self.put_inode(ino, &node)?;
        if node.links == 0 && !self.open.contains_key(&ino) {
            self.free_inode(ino)?;
        }
        Ok(())
    }

    fn free_inode(&mut self, ino: u32) -> Result<(), Error> {
        let mut node = self.inode(ino)?;
        self.cut(&mut node, 0)?;
        let (block, at) = self.inode_place(ino);
        self.store.with_mut(block, Use::Meta, |b| b[at..at + INODE_SIZE].fill(0))?;
        self.set_bit(self.sb.imap, ino, false)?;
        self.free_inodes += 1;
        Ok(())
    }

    /// files that were deleted while open when the power went out
    fn drop_orphans(&mut self) -> Result<(), Error> {
        for ino in 1..self.sb.inodes {
            if self.raw_inode(ino)?.is_some_and(|node| node.links == 0) {
                self.begin()?;
                self.free_inode(ino)?;
            }
        }
        self.commit()
    }

    // ---- blocks ----

    /// block number of file block `index`, 0 where nothing was ever written
    pub(crate) fn find_block(&mut self, node: &Inode, index: u32) -> Result<u32, Error> {
        let (root, steps, depth) = route(index)?;
        let mut block = node.ptr[root];
        for step in &steps[..depth] {
            if block == 0 {
                return Ok(0);
            }
            self.in_data_area(block)?;
            block = self.store.with(block, |b| get32(b, step * 4))?;
        }
        if block != 0 {
            self.in_data_area(block)?;
        }
        Ok(block)
    }

    /// like find_block, but allocates what is missing, zeroed
    fn ensure_block(&mut self, node: &mut Inode, index: u32, content: Use) -> Result<u32, Error> {
        let (root, steps, depth) = route(index)?;
        let mut block = node.ptr[root];
        if block == 0 {
            block = self.alloc_block(if depth == 0 { content } else { Use::Meta })?;
            node.ptr[root] = block;
            node.blocks += 1;
        }
        for (level, step) in steps[..depth].iter().enumerate() {
            self.in_data_area(block)?;
            let mut next = self.store.with(block, |b| get32(b, step * 4))?;
            if next == 0 {
                next = self.alloc_block(if level + 1 == depth { content } else { Use::Meta })?;
                node.blocks += 1;
                self.store.with_mut(block, Use::Meta, |b| put32(b, step * 4, next))?;
            }
            block = next;
        }
        self.in_data_area(block)?;
        Ok(block)
    }

    pub(crate) fn in_data_area(&self, block: u32) -> Result<(), Error> {
        if block < self.sb.data || block >= self.sb.end() {
            return Err(Error::Corrupt("block number out of range"));
        }
        Ok(())
    }

    fn alloc_block(&mut self, content: Use) -> Result<u32, Error> {
        let from = self.next_block.clamp(self.sb.data, self.sb.end());
        let block = match self.find_free(self.sb.bmap, from, self.sb.end())? {
            Some(block) => block,
            None => self.find_free(self.sb.bmap, self.sb.data, from)?.ok_or(Error::NoSpace)?,
        };
        self.set_bit(self.sb.bmap, block, true)?;
        self.free_blocks -= 1;
        self.next_block = block + 1;
        self.store.zero(block, content)?;
        Ok(block)
    }

    fn free_block(&mut self, block: u32) -> Result<(), Error> {
        self.in_data_area(block)?;
        self.set_bit(self.sb.bmap, block, false)?;
        self.freed.insert(block);
        self.store.forget(block);
        Ok(())
    }

    /// free every block of a file from file block `keep` on
    fn cut(&mut self, node: &mut Inode, keep: usize) -> Result<(), Error> {
        for i in keep..DIRECT {
            if node.ptr[i] != 0 {
                self.free_block(node.ptr[i])?;
                node.ptr[i] = 0;
                node.blocks = node.blocks.saturating_sub(1);
            }
        }
        for (i, depth, before) in [(DIRECT, 1, DIRECT), (DIRECT + 1, 2, DIRECT + FANOUT)] {
            node.ptr[i] = self.cut_tree(node.ptr[i], depth, keep.saturating_sub(before), &mut node.blocks)?;
        }
        Ok(())
    }

    /// the same below a pointer block. gives the block back, or 0 if nothing is left of it
    fn cut_tree(&mut self, block: u32, depth: usize, keep: usize, owned: &mut u32) -> Result<u32, Error> {
        let span = if depth == 2 { FANOUT } else { 1 }; // file blocks behind each pointer
        if block == 0 || keep >= FANOUT * span {
            return Ok(block);
        }
        self.in_data_area(block)?;
        let pointers: Vec<u32> =
            self.store.with(block, |b| (0..FANOUT).map(|i| get32(b, i * 4)).collect())?;
        let mut changed = Vec::new();
        for (i, &p) in pointers.iter().enumerate().skip(keep / span).filter(|(_, p)| **p != 0) {
            let left = if depth == 2 {
                self.cut_tree(p, 1, keep.saturating_sub(i * span), owned)?
            } else {
                self.free_block(p)?;
                *owned = owned.saturating_sub(1);
                0
            };
            if left != p {
                changed.push(i);
            }
        }
        if keep == 0 {
            self.free_block(block)?;
            *owned = owned.saturating_sub(1);
            return Ok(0);
        }
        if !changed.is_empty() {
            self.store.with_mut(block, Use::Meta, |b| changed.iter().for_each(|i| put32(b, i * 4, 0)))?;
        }
        Ok(block)
    }

    // ---- bitmaps ----

    fn count_free(&mut self, start: u32, end: u32) -> Result<u32, Error> {
        let mut free = 0;
        for block in start..end {
            free += self.store.with(block, |b| b.iter().map(|x| x.count_zeros()).sum::<u32>())?;
        }
        Ok(free)
    }

    pub(crate) fn get_bit(&mut self, map: u32, n: u32) -> Result<bool, Error> {
        let bit = (n % BITS) as usize;
        self.store.with(map + n / BITS, |b| b[bit / 8] & (1 << (bit % 8)) != 0)
    }

    fn set_bit(&mut self, map: u32, n: u32, on: bool) -> Result<(), Error> {
        if self.get_bit(map, n)? == on {
            return Err(Error::Corrupt(if on { "allocated twice" } else { "freed twice" }));
        }
        let bit = (n % BITS) as usize;
        self.store.with_mut(map + n / BITS, Use::Meta, |b| b[bit / 8] ^= 1 << (bit % 8))
    }

    /// first free number in from..to, leaving out blocks that wait for the commit
    fn find_free(&mut self, map: u32, from: u32, to: u32) -> Result<Option<u32>, Error> {
        let mut n = from;
        while n < to {
            let base = n - n % BITS;
            let (first, last) = ((n - base) as usize, (to - base).min(BITS) as usize);
            let found = self.store.with(map + base / BITS, |b| {
                let mut bit = first;
                while bit < last {
                    if bit % 8 == 0 && b[bit / 8] == 0xFF {
                        bit += 8;
                    } else if b[bit / 8] & (1 << (bit % 8)) != 0 {
                        bit += 1;
                    } else {
                        return Some(bit as u32);
                    }
                }
                None
            })?;
            match found {
                Some(bit) if map == self.sb.bmap && self.freed.contains(&(base + bit)) => n = base + bit + 1,
                Some(bit) => return Ok(Some(base + bit)),
                None => n = base + BITS,
            }
        }
        Ok(None)
    }
}
