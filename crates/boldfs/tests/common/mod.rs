// a pretend disk with a write cache that forgets on power cuts, and a pretend
// filesystem in a map to compare BoldFS against
#![allow(dead_code)]

use boldfs::{Device, Error, Fs, Kind, BLOCK};
use std::collections::BTreeMap;

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

#[derive(Clone)]
pub struct Disk {
    /// what reads see
    pub now: Vec<u8>,
    /// what is on the platter for sure
    pub stable: Vec<u8>,
    /// blocks written since the last flush
    pub pending: Vec<u32>,
    pub writes: usize,
    /// the power goes out at this write
    pub cut_at: Option<usize>,
}

impl Disk {
    pub fn new(blocks: usize) -> Disk {
        let zeros = vec![0; blocks * BLOCK];
        Disk { now: zeros.clone(), stable: zeros, pending: vec![], writes: 0, cut_at: None }
    }

    fn dead(&self) -> bool {
        self.cut_at.is_some_and(|at| self.writes >= at)
    }

    /// what the disk holds after a power cut: of everything not flushed yet, any
    /// 512 byte sector may or may not have made it
    pub fn after_power_cut(&self, rng: &mut Rng) -> Disk {
        let mut bytes = self.stable.clone();
        let mood = rng.below(4);
        for block in &self.pending {
            let start = *block as usize * BLOCK;
            for sector in (start..start + BLOCK).step_by(512) {
                let kept = match mood {
                    0 => false,
                    1 => true,
                    _ => rng.below(2) == 0,
                };
                if kept {
                    bytes[sector..sector + 512].copy_from_slice(&self.now[sector..sector + 512]);
                }
            }
        }
        Disk { now: bytes.clone(), stable: bytes, pending: vec![], writes: 0, cut_at: None }
    }
}

impl Device for Disk {
    fn blocks(&self) -> u32 {
        (self.now.len() / BLOCK) as u32
    }
    fn read(&mut self, block: u32, buf: &mut [u8]) -> Result<(), Error> {
        assert_eq!(buf.len() % BLOCK, 0);
        if self.dead() {
            return Err(Error::Io);
        }
        let at = block as usize * BLOCK;
        buf.copy_from_slice(self.now.get(at..at + buf.len()).ok_or(Error::Io)?);
        Ok(())
    }
    fn write(&mut self, block: u32, buf: &[u8]) -> Result<(), Error> {
        assert_eq!(buf.len() % BLOCK, 0);
        for (i, part) in buf.chunks(BLOCK).enumerate() {
            if self.dead() {
                return Err(Error::Io);
            }
            self.writes += 1;
            let at = (block as usize + i) * BLOCK;
            self.now.get_mut(at..at + BLOCK).ok_or(Error::Io)?.copy_from_slice(part);
            self.pending.push(block + i as u32);
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        if self.dead() {
            return Err(Error::Io);
        }
        for block in self.pending.drain(..) {
            let at = block as usize * BLOCK;
            self.stable[at..at + BLOCK].copy_from_slice(&self.now[at..at + BLOCK]);
        }
        Ok(())
    }
}

pub fn fresh(blocks: usize) -> Fs<Disk> {
    let mut disk = Disk::new(blocks);
    boldfs::format(&mut disk, "test", 7, 1000).unwrap();
    Fs::mount(disk).unwrap()
}

/// path -> contents, None for directories
pub type Tree = BTreeMap<String, Option<Vec<u8>>>;

pub fn tree(fs: &mut Fs<Disk>) -> Tree {
    let mut out = Tree::new();
    let mut todo = vec!["/".to_string()];
    while let Some(dir) = todo.pop() {
        for e in fs.read_dir(&dir).unwrap() {
            let path = format!("{}/{}", dir.trim_end_matches('/'), e.name);
            match e.kind {
                Kind::Dir => {
                    out.insert(path.clone(), None);
                    todo.push(path);
                }
                Kind::File => {
                    let mut bytes = vec![0; fs.stat(e.ino).unwrap().size as usize];
                    assert_eq!(fs.read(e.ino, 0, &mut bytes).unwrap(), bytes.len());
                    out.insert(path, Some(bytes));
                }
            }
        }
    }
    out
}

pub fn healthy(fs: &mut Fs<Disk>) {
    let report = fs.check().unwrap();
    assert!(report.problems.is_empty(), "{:#?}", report.problems);
}

pub fn put(fs: &mut Fs<Disk>, path: &str, data: &[u8]) -> Result<(), Error> {
    let ino = match fs.lookup(path) {
        Ok(ino) => ino,
        Err(Error::NotFound) => fs.create(path)?,
        Err(e) => return Err(e),
    };
    fs.truncate(ino, 0)?;
    if fs.write(ino, 0, data)? < data.len() {
        Err(Error::NoSpace)
    } else {
        Ok(())
    }
}
