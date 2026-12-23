// random operations, compared with a map after every step
mod common;
use boldfs::{Device, Error, Fs, BLOCK};
use common::*;

fn is_dir(t: &Tree, p: &str) -> bool {
    p == "/" || matches!(t.get(p), Some(None))
}
fn parent(p: &str) -> &str {
    match p.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &p[..i],
    }
}
fn has_children(t: &Tree, p: &str) -> bool {
    t.keys().any(|k| k.starts_with(&format!("{p}/")))
}

/// a few short names, so that operations meet each other
fn some_path(rng: &mut Rng) -> String {
    let depth = 1 + rng.below(3);
    (0..depth).map(|_| format!("/{}", ["a", "b", "c", "longer-name", "e"][rng.below(5)])).collect()
}

/// did it work? it must, exactly when the map says so, unless the disk is dead
fn settle<T>(r: Result<T, Error>, expected: bool, what: &str) -> Result<bool, Error> {
    match r {
        Err(Error::Io) => Err(Error::Io),
        r => {
            assert_eq!(r.is_ok(), expected, "{what}: {:?}", r.err());
            Ok(expected)
        }
    }
}

/// one random operation on both, which must agree on the outcome.
/// in_place: also overwrite the middle of files, which is not atomic
pub fn step(fs: &mut Fs<Disk>, t: &mut Tree, rng: &mut Rng, in_place: bool) -> Result<(), Error> {
    let p = some_path(rng);
    let exists = t.contains_key(&p);
    let parent_ok = is_dir(t, parent(&p));
    match rng.below(12) {
        0 | 1 => {
            if settle(fs.mkdir(&p), !exists && parent_ok, &format!("mkdir {p}"))? {
                t.insert(p, None);
            }
        }
        2 => {
            if settle(fs.create(&p), !exists && parent_ok, &format!("create {p}"))? {
                t.insert(p, Some(vec![]));
            }
        }
        3 => {
            if settle(fs.unlink(&p), matches!(t.get(&p), Some(Some(_))), &format!("unlink {p}"))? {
                t.remove(&p);
            }
        }
        4 => {
            let ok = matches!(t.get(&p), Some(None)) && !has_children(t, &p);
            if settle(fs.rmdir(&p), ok, &format!("rmdir {p}"))? {
                t.remove(&p);
            }
        }
        5 | 6 => {
            let q = some_path(rng);
            let ok = exists
                && (p == q
                    || is_dir(t, parent(&q))
                        && !q.starts_with(&format!("{p}/"))
                        && match (&t[&p], t.get(&q)) {
                            (_, None) => true,
                            (Some(_), Some(Some(_))) => true,
                            (None, Some(None)) => !has_children(t, &q),
                            _ => false,
                        });
            if settle(fs.rename(&p, &q), ok, &format!("rename {p} {q}"))? && p != q {
                let moved: Vec<String> =
                    t.keys().filter(|k| **k == p || k.starts_with(&format!("{p}/"))).cloned().collect();
                for k in moved {
                    let v = t.remove(&k).unwrap();
                    t.insert(format!("{q}{}", &k[p.len()..]), v);
                }
            }
        }
        _ => {
            let Some(Some(content)) = t.get_mut(&p) else { return Ok(()) };
            let ino = fs.lookup(&p)?;
            match rng.below(4) {
                0 => {
                    let size = rng.below(3 * content.len() / 2 + 2);
                    // this one may be permanent already when the power goes out
                    content.resize(size, 0);
                    fs.truncate(ino, size as u64)?;
                }
                1 if in_place => {
                    let at = rng.below(content.len() + 9000);
                    let len = rng.below(20_000);
                    let data = rng.bytes(len);
                    assert_eq!(fs.write(ino, at as u64, &data)?, len);
                    if len > 0 {
                        content.resize(content.len().max(at + len), 0);
                        content[at..at + len].copy_from_slice(&data);
                    }
                }
                _ => {
                    let len = [10, 500, BLOCK, 30_000][rng.below(4)];
                    let data = rng.bytes(1 + rng.0 as usize % len);
                    assert_eq!(fs.write(ino, content.len() as u64, &data)?, data.len());
                    content.extend(data);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn behaves_like_a_map() {
    let threads: Vec<_> = (0..12u64)
        .map(|seed| {
            std::thread::spawn(move || {
                let mut rng = Rng(seed);
                let (mut fs, mut t) = (fresh(8192), Tree::new());
                for i in 0..1500 {
                    step(&mut fs, &mut t, &mut rng, true).unwrap();
                    match rng.below(60) {
                        0 => fs.commit().unwrap(),
                        1 => fs = Fs::mount(fs.unmount().unwrap()).unwrap(),
                        _ => {}
                    }
                    if i % 50 == 0 {
                        healthy(&mut fs);
                        assert!(tree(&mut fs) == t, "seed {seed} step {i}");
                    }
                }
                healthy(&mut fs);
                assert!(tree(&mut fs) == t);
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
}

/// cut the power at every single write of a workload. what comes back must be
/// healthy, and exactly the state after one of the operations: not older than
/// the last commit that finished, not newer than the one that was running
#[test]
fn survives_a_power_cut_at_any_write() {
    let cuts: usize = std::thread::scope(|s| {
        let workers: Vec<_> = (0..16u64)
            .map(|w| s.spawn(move || (0..3).map(|i| cut_everywhere(w + i * 16)).sum::<usize>()))
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).sum()
    });
    println!("{cuts} power cuts");
    assert!(cuts > 2000);
}

fn cut_everywhere(seed: u64) -> usize {
    let mut cut = 1;
    loop {
        let mut rng = Rng(seed * 1000);
        let mut fs = fresh(1024);
        fs.device().writes = 0;
        fs.device().cut_at = Some(cut);
        let mut states = vec![Tree::new()];
        let mut committed = 0;
        let mut alive = true;
        for i in 0..160 {
            let mut t = states[i].clone();
            let ok = step(&mut fs, &mut t, &mut rng, false).is_ok();
            states.push(t);
            if !ok {
                alive = false;
                break;
            }
            if rng.below(8) == 0 {
                if fs.commit().is_err() {
                    alive = false;
                    break;
                }
                committed = i + 1;
            }
        }
        if alive {
            return cut - 1; // got through without reaching the cut
        }
        let mut luck = Rng(seed ^ (cut as u64) << 20);
        let disk = fs.device().after_power_cut(&mut luck);
        let mut fs = Fs::mount(disk).unwrap_or_else(|e| panic!("seed {seed} cut {cut}: {e}"));
        healthy(&mut fs);
        let found = tree(&mut fs);
        assert!(
            states[committed..].contains(&found),
            "seed {seed} cut {cut}: not a state between operation {committed} and {}",
            states.len() - 1
        );
        // and it has to be usable
        put(&mut fs, "/after", b"still works").unwrap();
        fs.commit().unwrap();
        healthy(&mut fs);
        cut += 1;
    }
}

/// a power cut while recovering from a power cut
#[test]
fn recovery_can_be_interrupted() {
    for seed in 0..60 {
        let mut rng = Rng(seed);
        let (mut fs, mut t) = (fresh(1024), Tree::new());
        fs.device().writes = 0;
        fs.device().cut_at = Some(20 + rng.below(300));
        while step(&mut fs, &mut t, &mut rng, false).is_ok() && fs.commit().is_ok() {}
        let disk = fs.device().after_power_cut(&mut rng);
        let whole = tree(&mut Fs::mount(disk.clone()).unwrap());
        for cut in 0.. {
            let mut again = disk.clone();
            again.cut_at = Some(cut);
            if let Ok(mut fs) = Fs::mount(again.clone()) {
                assert!(tree(&mut fs) == whole);
                break;
            }
            // the failed mount consumed the disk, so replay what it wrote by hand
            let mut probe = Probe { disk: again, left: cut };
            let _ = Fs::mount(&mut probe);
            let mut fs = Fs::mount(probe.disk.after_power_cut(&mut rng)).unwrap();
            healthy(&mut fs);
            assert!(tree(&mut fs) == whole, "seed {seed} cut {cut}");
        }
    }
}

struct Probe {
    disk: Disk,
    left: usize,
}
impl Device for &mut Probe {
    fn blocks(&self) -> u32 {
        self.disk.blocks()
    }
    fn read(&mut self, block: u32, buf: &mut [u8]) -> Result<(), Error> {
        self.disk.cut_at = None;
        self.disk.read(block, buf)
    }
    fn write(&mut self, block: u32, buf: &[u8]) -> Result<(), Error> {
        for (i, part) in buf.chunks(BLOCK).enumerate() {
            self.left = self.left.checked_sub(1).ok_or(Error::Io)?;
            self.disk.cut_at = None;
            self.disk.write(block + i as u32, part)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        self.disk.cut_at = None;
        if self.left == 0 {
            Err(Error::Io)
        } else {
            self.disk.flush()
        }
    }
}

/// damaged disks may give errors and wrong contents, but never a panic or a hang
#[test]
fn damage_does_not_panic() {
    std::thread::scope(|s| {
        for worker in 0..12u64 {
            s.spawn(move || {
                let mut rng = Rng(worker + 99);
                let (mut fs, mut t) = (fresh(1024), Tree::new());
                for _ in 0..300 {
                    step(&mut fs, &mut t, &mut rng, true).unwrap();
                }
                let good = fs.unmount().unwrap();
                let first = 1 + rng.below(3);
                for _ in 0..250 {
                    let mut disk = good.clone();
                    for _ in 0..first + rng.below(40) {
                        // mostly in the metadata at the front
                        let blocks = if rng.below(4) == 0 { 1024 } else { 60 };
                        let at = BLOCK + rng.below((blocks - 1) * BLOCK);
                        disk.now[at] = if rng.below(2) == 0 { 0xFF } else { rng.next() as u8 };
                    }
                    let Ok(mut fs) = Fs::mount(disk) else { continue };
                    let _ = fs.check();
                    for path in t.keys() {
                        if let Ok(ino) = fs.lookup(path) {
                            let _ = fs.read(ino, 0, &mut [0; 50_000]);
                            let _ = fs.write(ino, 100, &[1; 5000]);
                            let _ = fs.truncate(ino, 50);
                        }
                        let _ = fs.rename(path, "/moved");
                        let _ = fs.create("/new");
                        let _ = fs.unlink(path);
                        let _ = fs.rmdir(path);
                    }
                    let _ = fs.commit();
                }
            });
        }
    });
}
