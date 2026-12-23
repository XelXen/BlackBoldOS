// consistency check: walk everything reachable from the root and compare it to
// what the maps and link counts claim. finds damage, changes nothing.

use crate::fs::Fs;
use crate::layout::*;
use crate::{dir, Device, Error};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Debug, Default)]
pub struct Report {
    pub files: u32,
    pub dirs: u32,
    pub blocks: u32,
    pub problems: Vec<String>,
}

struct Walk {
    report: Report,
    seen: BTreeMap<u32, u32>,
    taken: Vec<bool>,
}

impl<D: Device> Fs<D> {
    pub fn check(&mut self) -> Result<Report, Error> {
        let mut w = Walk {
            report: Report::default(),
            seen: BTreeMap::new(),
            taken: vec![false; self.sb.blocks as usize],
        };
        for block in (0..self.sb.data).chain([self.sb.end()]) {
            w.taken[block as usize] = true;
        }

        w.seen.insert(ROOT, 1);
        let mut todo = vec![(ROOT, String::from("/"))];
        // deleted but still open: not in any directory, and that is fine
        let open: Vec<u32> = self.open.keys().copied().collect();
        for ino in open {
            if self.raw_inode(ino)?.is_some_and(|n| n.links == 0) {
                w.seen.insert(ino, 0);
                todo.push((ino, format!("(deleted inode {ino})")));
            }
        }
        while let Some((ino, path)) = todo.pop() {
            let Some(node) = self.raw_inode(ino)? else {
                w.report.problems.push(format!("{path}: inode {ino} is free"));
                continue;
            };
            self.check_blocks(&node, &path, &mut w)?;
            match node.kind {
                Kind::File => w.report.files += 1,
                Kind::Dir => {
                    w.report.dirs += 1;
                    self.check_dir(&node, &path, &mut w, &mut todo)?;
                }
            }
        }

        for ino in 1..self.sb.inodes {
            let node = self.raw_inode(ino)?;
            let marked = self.get_bit(self.sb.imap, ino)?;
            if marked != node.is_some() {
                w.report
                    .problems
                    .push(format!("inode {ino}: map says {}", if marked { "used" } else { "free" }));
            }
            match (node, w.seen.get(&ino)) {
                (Some(node), Some(&links)) if node.links as u32 != links => {
                    w.report.problems.push(format!("inode {ino}: {} links, found {links}", node.links))
                }
                (Some(_), None) => w.report.problems.push(format!("inode {ino}: not in any directory")),
                _ => {}
            }
        }
        let mut free = 0;
        for block in 0..self.sb.blocks {
            let marked = self.get_bit(self.sb.bmap, block)?;
            free += !marked as u32;
            match (marked, w.taken[block as usize]) {
                (true, false) => {
                    w.report.problems.push(format!("block {block}: marked used, belongs to nothing"))
                }
                (false, true) => w.report.problems.push(format!("block {block}: in use, marked free")),
                _ => {}
            }
        }
        if free != self.usage().free_blocks {
            w.report.problems.push(format!("{free} blocks are free, expected {}", self.usage().free_blocks));
        }
        Ok(w.report)
    }

    fn check_dir(
        &mut self,
        node: &Inode,
        path: &str,
        w: &mut Walk,
        todo: &mut Vec<(u32, String)>,
    ) -> Result<(), Error> {
        if !node.size.is_multiple_of(BLOCK as u64) {
            w.report.problems.push(format!("{path}: odd directory size {}", node.size));
        }
        let mut names = BTreeSet::new();
        for index in 0..(node.size / BLOCK as u64) as u32 {
            let Ok(block) = self.dir_block(node, index) else {
                w.report.problems.push(format!("{path}: directory block {index} is missing"));
                break; // a damaged size could mean billions of them
            };
            let entries = self.store.with(block, |b| {
                dir::records(b)
                    .filter(|r| !matches!(r, Ok(r) if r.ino == 0))
                    .map(|r| r.map(|r| (r.ino, r.kind, String::from_utf8_lossy(r.name).into_owned())))
                    .collect::<Vec<_>>()
            })?;
            for entry in entries {
                let Ok((ino, kind, name)) = entry else {
                    w.report.problems.push(format!("{path}: broken directory record"));
                    break;
                };
                let full = format!("{}/{name}", path.trim_end_matches('/'));
                if dir::valid_name(&name).is_err() || !names.insert(name) {
                    w.report.problems.push(format!("{full}: bad or repeated name"));
                }
                if ino >= self.sb.inodes {
                    w.report.problems.push(format!("{full}: inode {ino} does not exist"));
                    continue;
                }
                if self.raw_inode(ino)?.is_some_and(|n| Some(n.kind) != kind) {
                    w.report.problems.push(format!("{full}: directory and inode disagree on the kind"));
                }
                let links = w.seen.entry(ino).or_insert(0);
                *links += 1;
                if *links == 1 {
                    todo.push((ino, full));
                } else if kind == Some(Kind::Dir) {
                    w.report.problems.push(format!("{full}: directory with two names"));
                }
            }
        }
        Ok(())
    }

    fn check_blocks(&mut self, node: &Inode, path: &str, w: &mut Walk) -> Result<(), Error> {
        let mut found = 0;
        // (block, levels of pointers below it, file block it starts at)
        let mut todo: Vec<(u32, usize, u64)> = Vec::new();
        for (i, &p) in node.ptr.iter().enumerate() {
            let (depth, first) = match i.checked_sub(DIRECT) {
                None => (0, i),
                Some(0) => (1, DIRECT),
                Some(_) => (2, DIRECT + FANOUT),
            };
            todo.push((p, depth, first as u64));
        }
        while let Some((block, depth, first)) = todo.pop() {
            if block == 0 {
                continue;
            }
            if self.in_data_area(block).is_err() {
                w.report.problems.push(format!("{path}: block {block} is outside the data area"));
                continue;
            }
            if core::mem::replace(&mut w.taken[block as usize], true) {
                w.report.problems.push(format!("{path}: block {block} belongs to something else too"));
                continue;
            }
            found += 1;
            if first >= node.size.div_ceil(BLOCK as u64) {
                w.report.problems.push(format!("{path}: block {block} lies past the end"));
            }
            if depth > 0 {
                let span = if depth == 2 { FANOUT as u64 } else { 1 };
                let pointers: Vec<u32> =
                    self.store.with(block, |b| (0..FANOUT).map(|i| get32(b, i * 4)).collect())?;
                todo.extend(
                    pointers.iter().enumerate().map(|(i, &p)| (p, depth - 1, first + i as u64 * span)),
                );
            }
        }
        if found != node.blocks {
            w.report.problems.push(format!("{path}: owns {found} blocks, inode says {}", node.blocks));
        }
        w.report.blocks += found;
        Ok(())
    }
}
