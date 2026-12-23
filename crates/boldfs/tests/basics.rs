mod common;
use boldfs::{normalize, Device, Error, Fs, Kind, BLOCK, ROOT};
use common::*;

#[test]
fn files_and_directories() {
    let mut fs = fresh(1024);
    fs.mkdir("/home").unwrap();
    fs.mkdir("/home/a").unwrap();
    put(&mut fs, "/home/a/note", b"hello").unwrap();
    assert_eq!(fs.create("/home/a/note"), Err(Error::Exists));
    assert_eq!(fs.create("/nope/x"), Err(Error::NotFound));
    assert_eq!(fs.create("/home/a/note/x"), Err(Error::NotDir));
    assert_eq!(fs.lookup("/home/a/note/x"), Err(Error::NotDir));
    assert_eq!(fs.unlink("/home/a"), Err(Error::IsDir));
    assert_eq!(fs.rmdir("/home/a"), Err(Error::NotEmpty));
    assert_eq!(fs.rmdir("/home/a/note"), Err(Error::NotDir));
    assert_eq!(fs.rmdir("/"), Err(Error::Root));
    assert_eq!(fs.mkdir("/"), Err(Error::Exists));
    for bad in ["/.", "/..", "/home/\0"] {
        assert_eq!(fs.create(bad), Err(Error::BadName), "{bad:?}");
    }
    assert_eq!(fs.create(&format!("/{}", "x".repeat(256))), Err(Error::NameTooLong));
    fs.create(&format!("/{}", "x".repeat(255))).unwrap();
    healthy(&mut fs);

    let mut fs = Fs::mount(fs.unmount().unwrap()).unwrap();
    assert_eq!(fs.recovery(), (true, 0));
    let ino = fs.lookup("/home/a/note").unwrap();
    let mut buf = [0; 10];
    assert_eq!(fs.read(ino, 0, &mut buf), Ok(5));
    assert_eq!(&buf[..5], b"hello");
    assert_eq!(fs.read(ino, 3, &mut buf), Ok(2));
    assert_eq!(fs.read(ino, 5, &mut buf), Ok(0));
    fs.unlink("/home/a/note").unwrap();
    fs.rmdir("/home/a").unwrap();
    assert_eq!(fs.lookup("/home/a"), Err(Error::NotFound));
    healthy(&mut fs);
}

#[test]
fn rename_rules() {
    let mut fs = fresh(1024);
    fs.mkdir("/d").unwrap();
    fs.mkdir("/d/sub").unwrap();
    fs.mkdir("/empty").unwrap();
    put(&mut fs, "/a", b"aaa").unwrap();
    put(&mut fs, "/b", b"bbb").unwrap();
    assert_eq!(fs.rename("/d", "/d/sub/x"), Err(Error::IntoItself));
    assert_eq!(fs.rename("/a", "/d"), Err(Error::IsDir));
    assert_eq!(fs.rename("/d", "/a"), Err(Error::NotDir));
    assert_eq!(fs.rename("/empty", "/d"), Err(Error::NotEmpty));
    assert_eq!(fs.rename("/none", "/x"), Err(Error::NotFound));
    fs.rename("/a", "/a").unwrap();
    fs.rename("/a", "/b").unwrap(); // replaces b
    assert_eq!(fs.lookup("/a"), Err(Error::NotFound));
    assert_eq!(tree(&mut fs)["/b"].as_deref(), Some(&b"aaa"[..]));
    fs.rename("/d", "/empty").unwrap(); // over an empty directory
    fs.rename("/b", "/empty/sub/deep").unwrap();
    let paths: Vec<String> = tree(&mut fs).into_keys().collect();
    assert_eq!(paths, ["/empty", "/empty/sub", "/empty/sub/deep"]);
    healthy(&mut fs);
}

#[test]
fn hard_links_and_open_files() {
    let mut fs = fresh(1024);
    let before = fs.usage();
    put(&mut fs, "/a", &[7; 9000]).unwrap();
    fs.link("/a", "/b").unwrap();
    assert_eq!(fs.link("/a", "/b"), Err(Error::Exists));
    let ino = fs.lookup("/a").unwrap();
    assert_eq!(fs.stat(ino).unwrap().links, 2);
    fs.rename("/a", "/b").unwrap(); // both are the same file: nothing happens
    fs.unlink("/a").unwrap();
    healthy(&mut fs);

    // deleted while open: contents stay until the last close
    fs.open(ino);
    fs.unlink("/b").unwrap();
    healthy(&mut fs);
    let mut buf = [0; 10];
    assert_eq!(fs.read(ino, 8995, &mut buf), Ok(5));
    fs.close(ino).unwrap();
    healthy(&mut fs);
    assert_eq!(fs.usage().free_inodes, before.free_inodes);

    // same, but the power goes out before the close
    put(&mut fs, "/c", &[1; 5000]).unwrap();
    let ino = fs.lookup("/c").unwrap();
    fs.open(ino);
    fs.unlink("/c").unwrap();
    fs.commit().unwrap();
    let disk = fs.device().after_power_cut(&mut Rng(1));
    let mut fs = Fs::mount(disk).unwrap();
    assert!(!fs.recovery().0);
    healthy(&mut fs);
    assert_eq!(fs.usage().free_inodes, before.free_inodes);
}

#[test]
fn big_and_sparse_files() {
    let mut fs = fresh(8192);
    let start = fs.usage().free_blocks;
    // reaches into the double indirect blocks, written in uneven steps
    let data = Rng(3).bytes(6 << 20);
    let ino = fs.create("/big").unwrap();
    for (i, part) in data.chunks(77_777).enumerate() {
        assert_eq!(fs.write(ino, i as u64 * 77_777, part), Ok(part.len()));
    }
    healthy(&mut fs);
    let mut fs = Fs::mount(fs.unmount().unwrap()).unwrap();
    let mut back = vec![0; data.len()];
    assert_eq!(fs.read(ino, 0, &mut back), Ok(data.len()));
    assert!(back == data);

    // cut inside the double indirect part, then inside the direct one, then grow
    for size in [5_000_001u64, 4_243_456, 20_000, 5000] {
        fs.truncate(ino, size).unwrap();
        healthy(&mut fs);
    }
    fs.truncate(ino, 9000).unwrap();
    let mut back = vec![1; 9000];
    fs.read(ino, 0, &mut back).unwrap();
    assert!(back[..5000] == data[..5000] && back[5000..].iter().all(|b| *b == 0));

    // a byte far out only costs the blocks on the way there
    let hole = fs.create("/hole").unwrap();
    fs.write(hole, 1 << 30, b"!").unwrap();
    assert_eq!(fs.stat(hole).unwrap().blocks, 3);
    let mut buf = [9; 4];
    assert_eq!(fs.read(hole, (1 << 30) - 3, &mut buf), Ok(4));
    assert_eq!(&buf, b"\0\0\0!");
    assert_eq!(fs.write(hole, boldfs::MAX_FILE, b"x"), Err(Error::TooBig));
    healthy(&mut fs);

    fs.unlink("/hole").unwrap();
    fs.unlink("/big").unwrap();
    fs.commit().unwrap();
    // the root directory keeps its one block
    assert_eq!(fs.usage().free_blocks, start - 1);
}

#[test]
fn many_names_in_one_directory() {
    let mut fs = fresh(4096);
    let names: Vec<String> = (0..900).map(|i| format!("/file-{i}-{}", "y".repeat(i % 40))).collect();
    for n in &names {
        fs.create(n).unwrap();
    }
    assert_eq!(fs.read_dir("/").unwrap().len(), 900);
    for n in names.iter().step_by(2) {
        fs.unlink(n).unwrap();
    }
    healthy(&mut fs);
    let size = fs.stat(ROOT).unwrap().size;
    for n in names.iter().step_by(2) {
        fs.create(n).unwrap(); // the gaps are used again
    }
    assert!(fs.stat(ROOT).unwrap().size <= size + BLOCK as u64);
    healthy(&mut fs);
}

#[test]
fn full_disk() {
    let mut fs = fresh(256);
    let start = fs.usage();
    for round in 0..3 {
        let ino = fs.create("/fill").unwrap();
        let mut at = 0;
        loop {
            match fs.write(ino, at, &[round; 10_000]) {
                Ok(n) => at += n as u64,
                Err(e) => {
                    assert_eq!(e, Error::NoSpace);
                    break;
                }
            }
        }
        assert!(at > 100 * BLOCK as u64);
        healthy(&mut fs);
        // whatever happens to work now, the disk stays consistent
        for i in 0..20 {
            let _ = fs.create(&format!("/n{i}"));
            let _ = fs.mkdir(&format!("/d{i}"));
            let _ = fs.create(&format!("/d{i}/x"));
        }
        healthy(&mut fs);
        for i in 0..20 {
            let _ = fs.unlink(&format!("/n{i}"));
            let _ = fs.unlink(&format!("/d{i}/x"));
            let _ = fs.rmdir(&format!("/d{i}"));
        }
        fs.unlink("/fill").unwrap();
        fs.commit().unwrap();
        healthy(&mut fs);
    }
    assert_eq!(fs.usage().free_inodes, start.free_inodes);
    assert!(start.free_blocks - fs.usage().free_blocks <= 1);

    while fs.create(&format!("/{}", fs.usage().free_inodes)).is_ok() {}
    assert_eq!(fs.usage().free_inodes, 0);
    healthy(&mut fs);
}

#[test]
fn superblock_copy_is_used_only_for_our_own_disks() {
    let mut disk = fresh(512).unmount().unwrap();
    disk.now[100] ^= 1;
    let mut fs = Fs::mount(disk).unwrap();
    assert_eq!(fs.info().label(), "test");
    healthy(&mut fs);
    let mut disk = fs.unmount().unwrap();
    disk.now[..8].copy_from_slice(b"SOMEBODY");
    assert_eq!(Fs::mount(disk).err(), Some(Error::NotBoldFs));
    assert_eq!(Fs::mount(Disk::new(512)).err(), Some(Error::NotBoldFs));
    assert_eq!(boldfs::format(&mut Disk::new(100), "", 0, 0).err(), Some(Error::NoSpace));
}

#[test]
fn paths() {
    for (base, path, want) in [
        ("/home", "a", "/home/a"),
        ("/home", "/a", "/a"),
        ("/home", "../x/./y//z", "/x/y/z"),
        ("/", "../../..", "/"),
        ("/a/b", ".", "/a/b"),
        ("/a/b", "", "/a/b"),
    ] {
        assert_eq!(normalize(base, path), want);
    }
    let mut fs = fresh(256);
    assert_eq!(fs.lookup("/"), Ok(ROOT));
    assert_eq!(fs.stat(ROOT).unwrap().kind, Kind::Dir);
    let _ = fs.device().blocks();
}
