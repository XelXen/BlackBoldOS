//! Makes and looks into BoldFS disk images. Same filesystem code as the kernel.

use boldfs::{Device, Error, Fs, Kind, BLOCK};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

const HELP: &str = "\
usage: disk <command> <image> ...

  create <image> <MiB> [label]    new empty disk, never over an existing file
  sync <image> <dir> [/path]      copy a directory into it, replace what differs
  add <image> <dir> [/path]       the same, but leave files alone that exist already
  ls <image> [/path]              what is in it
  get <image> </path> [file]      copy a file out, to the screen without a name
  rm <image> </path>              delete a file
  check <image>                   look for damage";

struct Image(File);

fn io<T>(r: std::io::Result<T>) -> Result<T, Error> {
    r.map_err(|e| {
        eprintln!("disk: {e}");
        Error::Io
    })
}

impl Device for Image {
    fn blocks(&self) -> u32 {
        self.0.metadata().map_or(0, |m| m.len() / BLOCK as u64) as u32
    }
    fn read(&mut self, block: u32, buf: &mut [u8]) -> Result<(), Error> {
        io(self.0.seek(SeekFrom::Start(block as u64 * BLOCK as u64)))?;
        io(self.0.read_exact(buf))
    }
    fn write(&mut self, block: u32, buf: &[u8]) -> Result<(), Error> {
        io(self.0.seek(SeekFrom::Start(block as u64 * BLOCK as u64)))?;
        io(self.0.write_all(buf))
    }
    fn flush(&mut self) -> Result<(), Error> {
        io(self.0.sync_data())
    }
}

type Outcome<T> = Result<T, String>;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn open(path: &str) -> Outcome<Fs<Image>> {
    let file = File::options().read(true).write(true).open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut fs = Fs::mount(Image(file)).map_err(|e| format!("{path}: {e}"))?;
    fs.set_time(now());
    Ok(fs)
}

fn create(path: &str, mib: &str, label: &str) -> Outcome<()> {
    let mib: u64 = mib.parse().map_err(|_| format!("{mib} is not a number of MiB"))?;
    let file = File::options().read(true).write(true).create_new(true).open(path);
    let file = file.map_err(|e| format!("{path}: {e}"))?;
    file.set_len(mib << 20).map_err(|e| e.to_string())?;
    let now = now();
    boldfs::format(&mut Image(file), label, now, now).map_err(|e| e.to_string())?;
    Ok(())
}

/// true if the file in the image is the same already
fn same(fs: &mut Fs<Image>, ino: u32, data: &[u8]) -> bool {
    let Ok(stat) = fs.stat(ino) else { return false };
    let mut old = vec![0; data.len()];
    stat.kind == Kind::File
        && stat.size == data.len() as u64
        && fs.read(ino, 0, &mut old) == Ok(old.len())
        && old == data
}

/// gives the number of files that were written
fn copy_in(fs: &mut Fs<Image>, from: &Path, to: &str, replace: bool) -> Outcome<usize> {
    let failed = |e: Error| format!("{to}: {e}");
    if from.is_dir() {
        if to != "/" && fs.lookup(to) == Err(Error::NotFound) {
            fs.mkdir(to).map_err(failed)?;
        }
        let mut entries: Vec<_> = std::fs::read_dir(from)
            .and_then(|d| d.collect::<Result<_, _>>())
            .map_err(|e| format!("{}: {e}", from.display()))?;
        entries.sort_by_key(|e| e.file_name());
        let mut written = 0;
        for e in entries {
            let name = e.file_name().into_string().map_err(|n| format!("{n:?} is not unicode"))?;
            written += copy_in(fs, &e.path(), &format!("{}/{name}", to.trim_end_matches('/')), replace)?;
        }
        return Ok(written);
    }
    let data = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    match fs.lookup(to) {
        Ok(_) if !replace => return Ok(0),
        Ok(ino) if same(fs, ino, &data) => return Ok(0),
        Ok(_) | Err(Error::NotFound) => {}
        Err(e) => return Err(failed(e)),
    };
    // next to it first, then over it. like that there is always a complete one
    let new = format!("{to}.new");
    let _ = fs.unlink(&new);
    let ino = fs.create(&new).map_err(failed)?;
    if fs.write(ino, 0, &data).map_err(failed)? < data.len() {
        return Err(failed(Error::NoSpace));
    }
    fs.rename(&new, to).map_err(failed)?;
    Ok(1)
}

fn list(fs: &mut Fs<Image>, path: &str) -> Outcome<()> {
    let mut entries = fs.read_dir(path).map_err(|e| format!("{path}: {e}"))?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in entries {
        let full = format!("{}/{}", path.trim_end_matches('/'), e.name);
        let stat = fs.stat(e.ino).map_err(|e| format!("{full}: {e}"))?;
        println!("{:>10} {full}{}", stat.size, if e.kind == Kind::Dir { "/" } else { "" });
        if e.kind == Kind::Dir {
            list(fs, &full)?;
        }
    }
    Ok(())
}

fn get(fs: &mut Fs<Image>, path: &str) -> Outcome<Vec<u8>> {
    let failed = |e: Error| format!("{path}: {e}");
    let ino = fs.lookup(path).map_err(failed)?;
    let mut data = vec![0; fs.stat(ino).map_err(failed)?.size as usize];
    fs.read(ino, 0, &mut data).map_err(failed)?;
    Ok(data)
}

fn run(args: &[&str]) -> Outcome<()> {
    if let ["create", image, mib, rest @ ..] = args {
        return create(image, mib, rest.first().unwrap_or(&"BlackBold"));
    }
    let [command, image, rest @ ..] = args else { return Err(HELP.into()) };
    let mut fs = open(image)?;
    let target = |i: usize| boldfs::normalize("/", rest.get(i).unwrap_or(&"/"));
    match (*command, rest) {
        ("sync" | "add", [dir, ..]) => {
            let written = copy_in(&mut fs, Path::new(dir), &target(1), *command == "sync")?;
            println!("{written} files written");
        }
        ("ls", _) => list(&mut fs, &target(0))?,
        ("get", [path]) => {
            let data = get(&mut fs, path)?;
            std::io::stdout().write_all(&data).map_err(|e| e.to_string())?;
        }
        ("get", [path, file]) => {
            let data = get(&mut fs, path)?;
            std::fs::write(file, data).map_err(|e| format!("{file}: {e}"))?;
        }
        ("rm", [path]) => fs.unlink(path).map_err(|e| format!("{path}: {e}"))?,
        ("check", _) => {
            let (clean, restored) = fs.recovery();
            if !clean {
                println!("was not shut down properly, {restored} blocks restored from the journal");
            }
            let report = fs.check().map_err(|e| e.to_string())?;
            println!("{} files, {} directories, {} blocks in use", report.files, report.dirs, report.blocks);
            if !report.problems.is_empty() {
                return Err(report.problems.join("\n"));
            }
            println!("no problems found");
        }
        _ => return Err(HELP.into()),
    }
    fs.unmount().map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(|s| s.as_str()).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
