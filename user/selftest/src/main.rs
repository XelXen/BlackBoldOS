//! selftest [check...]: does the kernel keep its promises?

#![no_std]
#![no_main]

use core::arch::asm;
use core::hint::black_box;
use rt::process::{self, Group};
use rt::sys::{self, call};
use rt::*;

rt::main!(main);

const ME: &str = "/test/selftest";

type Check = (&'static str, fn());
const CHECKS: [Check; 16] = [
    ("arguments", arguments),
    ("memory", memory),
    ("files", files),
    ("directories", directories),
    ("mistakes", mistakes),
    ("bad pointers", bad_pointers),
    ("devices", devices),
    ("pipes", pipes),
    ("children", children),
    ("crashes", crashes),
    ("out of memory", out_of_memory),
    ("time", clocks),
    ("sharing the cpu", sharing),
    ("registers", registers),
    ("many programs", many),
    ("nothing is lost", nothing_is_lost),
];

fn main() -> i32 {
    let args = args();
    if let Some(role) = args.get(1).and_then(|a| a.strip_prefix('@')) {
        return play(role, &args[2..]);
    }
    let mut failed = 0;
    for (name, check) in CHECKS.iter().filter(|c| args.len() < 2 || args[1..].contains(&c.0)) {
        // each one is a program of its own, so that a panic only ends that one
        let start = time::uptime();
        if args.get(2) == Some(&"here") {
            check();
            return 0;
        }
        let status = process::run(ME, &["selftest", name, "here"]).unwrap();
        let ms = (time::uptime() - start) / 1_000_000;
        println!("{}: {name}, {ms} ms", if status == 0 { "ok" } else { "FAILED" });
        failed += (status != 0) as i32;
    }
    println!("SELFTEST {}", if failed == 0 { "PASS" } else { "FAIL" });
    failed
}

/// start this program again in one of the roles below
fn start(role: &str, args: &[&str], files: [u32; 3]) -> u32 {
    let role = format!("@{role}");
    let all: Vec<&str> = ["selftest", &role].iter().chain(args).copied().collect();
    process::spawn(ME, &all, files, Group::Same, false).unwrap()
}

fn status_of(role: &str) -> i32 {
    process::wait(start(role, &[], [0, 1, 2])).unwrap()
}

#[inline(never)]
fn dive(depth: u64) -> u64 {
    let local = black_box([depth; 64]);
    if depth == u64::MAX {
        0
    } else {
        dive(depth + 1) + local[(depth % 64) as usize]
    }
}

fn play(role: &str, args: &[&str]) -> i32 {
    let null = black_box(core::ptr::null_mut::<u8>());
    unsafe {
        match role {
            "status" => return args[0].parse().unwrap(),
            "args" => return (args != ["", "two words", "ünï", ""]) as i32,
            "read null" => _ = black_box(null.read_volatile()),
            "write null" => null.write_volatile(1),
            "write code" => (main as *const () as *mut u8).write_volatile(1),
            "run data" => {
                let code: Box<[u8]> = vec![0xC3; 16].into();
                let f: extern "C" fn() = core::mem::transmute(code.as_ptr());
                f();
            }
            "read kernel" => _ = black_box((0xFFFF_FFFF_8000_0000u64 as *const u8).read_volatile()),
            "jump to kernel" => asm!("jmp {}", in(reg) 0xFFFF_FFFF_8000_0000u64),
            "strange address" => _ = black_box((0x1234_5678_9ABC_DEF0u64 as *const u8).read_volatile()),
            "switch off interrupts" => asm!("cli"),
            "stop the cpu" => asm!("hlt"),
            "talk to a port" => asm!("out dx, al", in("dx") 0x3F8u16, in("al") b'!'),
            "divide by zero" => asm!("div {0:e}", in(reg) 0, inout("eax") 1 => _, inout("edx") 0 => _),
            "interrupt" => asm!("int 0x20"),
            "breakpoint" => asm!("int3"),
            "broken stack" => asm!("mov rsp, 0x5000", "push rax"),
            "stack overflow" => return dive(0) as i32,
            "panic" => panic!("this is a test"),
            "eat memory" => loop {
                let piece = sys::map(16 << 20).unwrap();
                (0..16 << 20).step_by(4096).for_each(|i| piece.add(i).write_volatile(1));
            },
            "sleep" => time::sleep(60_000).unwrap(),
            "count" => {
                // how far do I get in this time?
                let end = time::uptime() + 300_000_000;
                let mut n = 0u64;
                while time::uptime() < end {
                    n += 1;
                }
                fs::write(args[0], n.to_string().as_bytes()).unwrap();
            }
            "copy" => {
                let mut buf = vec![0; 10_000];
                loop {
                    match (fs::File { fd: 0 }).read(&mut buf).unwrap() {
                        0 => break,
                        n => fs::File { fd: 1 }.write_all(&buf[..n]).unwrap(),
                    }
                }
            }
            "orphan" => {
                start("late", &[], [0, 1, 2]);
            }
            "late" => {
                time::sleep(50).unwrap();
                fs::write("/test/late", b"I was here").unwrap();
            }
            "xmm" => return keep_xmm(args[0].parse().unwrap()),
            _ => panic!("no such role: {role}"),
        }
    }
    0
}

fn arguments() {
    let pid = start("args", &["", "two words", "ünï", ""], [0, 1, 2]);
    assert_eq!(process::wait(pid), Ok(0));
}

fn memory() {
    let mut big: Vec<Vec<u64>> = Vec::new();
    for round in 0..3 {
        for i in 0..20 {
            big.push((0..200_000).map(|n| n * i + round).collect());
        }
        big.retain(|v| v[1] % 3 != 0);
    }
    for v in &big {
        let step = v[1] - v[0];
        assert!(v.iter().enumerate().all(|(n, x)| *x == v[0] + n as u64 * step));
    }
    let zero = vec![0u8; 10_000_000];
    assert!(zero.iter().all(|b| *b == 0));
    let mut small: Vec<Box<[u8]>> = Vec::new();
    let mut size = 1;
    for i in 0..200_000usize {
        size = (size * 73 + 41) % 3000;
        small.push(vec![i as u8; size].into());
        if i % 3 == 0 {
            let gone = small.swap_remove(i % small.len());
            assert!(gone.iter().all(|b| *b == gone[0]));
        }
    }
    assert!(small.iter().all(|s| s.iter().all(|b| *b == s[0])));
    // a mapping can lose its end, but not its middle
    unsafe {
        let at = sys::map(16 * 4096).unwrap();
        assert_eq!(sys::unmap(at.add(4096), 4096), Err(Error::Invalid));
        sys::unmap(at.add(4 * 4096), 12 * 4096).unwrap();
        at.add(4 * 4096 - 1).write_volatile(1);
        sys::unmap(at, 4 * 4096).unwrap();
        assert_eq!(sys::unmap(at, 4096), Err(Error::Invalid));
    }
}

fn files() {
    let path = "/test/file";
    let _ = fs::remove(path);
    assert_eq!(fs::read(path), Err(Error::NotFound));
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 / 5) as u8).collect();
    fs::write(path, &data).unwrap();
    assert!(fs::read(path).unwrap() == data);
    let stat = fs::stat(path).unwrap();
    assert_eq!((stat.kind, stat.size, stat.links), (kind::FILE, 300_000, 1));
    assert!(time::now().abs_diff(stat.modified) < 10_000);

    let file = fs::File::with(path, open::READ | open::WRITE).unwrap();
    assert_eq!(file.seek(299_990), Ok(299_990));
    let mut buf = [0; 100];
    assert_eq!(file.read(&mut buf), Ok(10));
    assert_eq!(buf[..10], data[299_990..]);
    assert_eq!(file.read(&mut buf), Ok(0));
    assert_eq!(sys::seek(file.fd, -5, 2), Ok(299_995));
    assert_eq!(sys::seek(file.fd, -5, 1), Ok(299_990));
    assert_eq!(sys::seek(file.fd, -300_000, 1), Err(Error::Invalid));
    // a hole is full of zeros
    file.seek(400_000).unwrap();
    file.write_all(b"end").unwrap();
    let now = fs::read(path).unwrap();
    assert!(now.len() == 400_003 && now[300_000..400_000].iter().all(|b| *b == 0) && now.ends_with(b"end"));
    sys::truncate(file.fd, 5).unwrap();
    assert_eq!(fs::read(path).unwrap(), data[..5]);

    fs::File::append(path).unwrap().write_all(b"more").unwrap();
    assert_eq!(fs::read(path).unwrap()[5..], *b"more");
    assert_eq!(fs::File::with(path, open::WRITE | open::CREATE | open::NEW).err(), Some(Error::Exists));

    // still there for the one who has it open
    file.seek(0).unwrap();
    fs::remove(path).unwrap();
    assert_eq!(fs::stat(path), Err(Error::NotFound));
    assert_eq!(file.read_all().unwrap()[5..], *b"more");
    drop(file);

    fs::write("/test/a", b"a").unwrap();
    fs::link("/test/a", "/test/b").unwrap();
    assert_eq!(fs::stat("/test/b").unwrap().links, 2);
    fs::write("/test/c", b"c").unwrap();
    fs::rename("/test/c", "/test/a").unwrap();
    assert_eq!((fs::read("/test/a").unwrap(), fs::read("/test/b").unwrap()), (b"c".to_vec(), b"a".to_vec()));
    fs::replace("/test/a", b"new").unwrap();
    assert_eq!(fs::read("/test/a").unwrap(), b"new");
    fs::remove("/test/a").unwrap();
    fs::remove("/test/b").unwrap();
}

fn directories() {
    let _ = fs::remove_dir("/test/dir");
    fs::make_dir("/test/dir").unwrap();
    fs::change_dir("/test/dir").unwrap();
    assert_eq!(fs::current_dir(), "/test/dir");
    for i in 0..1000 {
        fs::write(&format!("file number {i:03}"), b"").unwrap();
    }
    let names: Vec<String> = fs::list(".").unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names.len(), 1000);
    assert_eq!((names[0].as_str(), names[999].as_str()), ("file number 000", "file number 999"));
    assert_eq!(fs::remove_dir("../dir"), Err(Error::NotEmpty));
    names.iter().for_each(|name| fs::remove(name).unwrap());
    fs::change_dir("..").unwrap();
    assert_eq!(fs::current_dir(), "/test");
    fs::remove_dir("dir").unwrap();
    assert_eq!(fs::change_dir("dir"), Err(Error::NotFound));
    let root: Vec<String> = fs::list("/").unwrap().into_iter().map(|e| e.name).collect();
    for name in ["bin", "dev", "home", "proc", "share", "test"] {
        assert!(root.iter().any(|n| n == name), "{name} is missing");
    }
}

fn mistakes() {
    assert_eq!(fs::File::create("/test").err(), Some(Error::IsDir));
    assert_eq!(fs::read("/test"), Err(Error::IsDir));
    assert_eq!(fs::File::open("/test/selftest/x").err(), Some(Error::NotDir));
    assert_eq!(fs::File::create("/nope/x").err(), Some(Error::NotFound));
    assert_eq!(fs::make_dir("/test"), Err(Error::Exists));
    assert_eq!(fs::remove("/test"), Err(Error::IsDir));
    assert_eq!(fs::remove_dir(ME), Err(Error::NotDir));
    assert_eq!(fs::remove_dir("/"), Err(Error::NotAllowed));
    assert_eq!(fs::rename("/test", "/test/x"), Err(Error::IntoItself));
    assert_eq!(fs::File::open("").err(), Some(Error::NotFound));
    assert_eq!(fs::File::create(&"x".repeat(300)).err(), Some(Error::BadName));
    assert_eq!(fs::File::create(&"x/".repeat(3000)).err(), Some(Error::BadName));
    assert_eq!(fs::File::create("/proc/version").err(), Some(Error::NotAllowed));
    assert_eq!(fs::File::create("/proc/new").err(), Some(Error::NotFound));
    assert_eq!(fs::remove("/dev/null"), Err(Error::NotAllowed));
    let file = fs::File::open(ME).unwrap();
    assert_eq!(file.write_all(b"x"), Err(Error::BadFile));
    assert_eq!(sys::truncate(file.fd, 0), Err(Error::BadFile));
    assert_eq!(sys::list(file.fd, &mut [0; 100]), Err(Error::NotDir));
    let write_only = fs::File::create("/test/w").unwrap();
    assert_eq!(write_only.read(&mut [0; 4]), Err(Error::BadFile));
    fs::remove("/test/w").unwrap();
    for fd in [77, u32::MAX] {
        assert_eq!(sys::read(fd, &mut [0; 4]), Err(Error::BadFile));
        assert_eq!(sys::close(fd), Err(Error::BadFile));
    }
    assert_eq!(process::spawn("/nope", &["x"], [0, 1, 2], Group::Same, false), Err(Error::NotFound));
    assert_eq!(
        process::spawn("/home/welcome.txt", &["x"], [0, 1, 2], Group::Same, false),
        Err(Error::NotAProgram)
    );
    assert_eq!(process::spawn("/test", &["x"], [0, 1, 2], Group::Same, false), Err(Error::IsDir));
    assert_eq!(process::spawn(ME, &["x"], [0, 1, 99], Group::Same, false), Err(Error::BadFile));
    assert_eq!(call(9999, [0; 4]), Err(Error::Invalid));
    assert_eq!(process::kill(12345), Err(Error::NoChild));
    // at some point there are enough open files
    let mut open = Vec::new();
    let error = loop {
        match fs::File::open("/dev/null") {
            Ok(file) => open.push(file),
            Err(e) => break e,
        }
    };
    assert_eq!((error, open.len()), (Error::TooManyFiles, 251));
}

fn bad_pointers() {
    let file = fs::File::open(ME).unwrap();
    let fd = file.fd as u64;
    let code = main as *const () as u64;
    let kernel = 0xFFFF_FFFF_8000_0000;
    for at in [0, 8, code, kernel, 0x7FFF_FFFF_FFF0, u64::MAX - 5, 0x1234_5678_9ABC_DEF0] {
        assert_eq!(call(rt::call::READ, [fd, at, 64, 0]), Err(Error::Invalid), "read to {at:x}");
        assert_eq!(call(rt::call::STAT_FD, [fd, at, 0, 0]), Err(Error::Invalid), "stat to {at:x}");
        assert_eq!(call(rt::call::PIPE, [at, 0, 0, 0]), Err(Error::Invalid), "pipe to {at:x}");
        if at != code {
            assert_eq!(call(rt::call::WRITE, [1, at, 64, 0]), Err(Error::Invalid), "write from {at:x}");
            assert_eq!(call(rt::call::OPEN, [at, 10, 1, 0]), Err(Error::Invalid), "open {at:x}");
            assert_eq!(call(rt::call::SPAWN, [at, 0, 0, 0]), Err(Error::Invalid), "spawn {at:x}");
        }
    }
    let _ = call(rt::call::MAP, [u64::MAX, 0, 0, 0]).unwrap_err();
    let _ = call(rt::call::MAP, [0, 0, 0, 0]).unwrap_err();
    assert_eq!(call(rt::call::UNMAP, [code & !0xFFF, 4096, 0, 0]), Err(Error::Invalid));
    // a buffer that ends where nothing is mapped
    let page = sys::map(4096).unwrap() as u64;
    assert_eq!(call(rt::call::READ, [fd, page + 4090, 64, 0]), Err(Error::Invalid));
    assert_eq!(call(rt::call::READ, [fd, page + 4090, 6, 0]), Ok(6));
}

fn devices() {
    let mut buf = [7u8; 100];
    let open = |name| fs::File::with(name, open::READ | open::WRITE).unwrap();
    assert_eq!(open("/dev/null").read(&mut buf), Ok(0));
    assert_eq!(open("/dev/null").write_all(b"gone"), Ok(()));
    assert_eq!(open("/dev/zero").read(&mut buf), Ok(100));
    assert_eq!(buf, [0; 100]);
    let mut other = [0u8; 100];
    assert_eq!(open("/dev/random").read(&mut buf), Ok(100));
    assert_eq!(open("/dev/random").read(&mut other), Ok(100));
    assert_ne!(buf, other);
    for entry in fs::list("/proc").unwrap() {
        let text = fs::read_text(&fs::join("/proc", &entry.name)).unwrap();
        assert!(!text.is_empty() && text.ends_with('\n'), "{}: {text:?}", entry.name);
    }
    assert!(fs::read_text("/proc/processes").unwrap().contains("selftest"));
}

fn pipes() {
    let [from, to] = sys::pipe().unwrap();
    let (from, to) = (fs::File { fd: from }, fs::File { fd: to });
    to.write_all(b"hello").unwrap();
    let mut buf = [0; 100];
    assert_eq!(from.read(&mut buf), Ok(5));
    assert_eq!(sys::poll(from.fd, 10), Ok(false));
    drop(to);
    assert_eq!(from.read(&mut buf), Ok(0));

    let [from, to] = sys::pipe().unwrap();
    let to = fs::File { fd: to };
    sys::close(from).unwrap();
    assert_eq!(to.write_all(b"hello"), Err(Error::BrokenPipe));

    // through another program, with more than what fits into the pipe
    let source = "/test/big";
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i >> 3) as u8 ^ i as u8).collect();
    fs::write(source, &data).unwrap();
    let file = fs::File::open(source).unwrap();
    let [from, to] = sys::pipe().unwrap();
    let pid = start("copy", &[], [file.fd, to, 2]);
    sys::close(to).unwrap();
    let copy = fs::File { fd: from }.read_all().unwrap();
    assert!(copy == data);
    assert_eq!(process::wait(pid), Ok(0));
    fs::remove(source).unwrap();
}

fn children() {
    assert_eq!(process::wait(0), Err(Error::NoChild));
    let pids: Vec<u32> = (0..5).map(|i| start("status", &[&(i * 50).to_string()], [0, 1, 2])).collect();
    for (i, pid) in pids.iter().enumerate().rev() {
        assert_eq!(process::wait(*pid), Ok(i as i32 * 50));
    }
    let pid = start("sleep", &[], [0, 1, 2]);
    assert_eq!(sys::wait(pid, false), Ok(None));
    process::kill(pid).unwrap();
    assert_eq!(process::wait(pid), Ok(status::KILLED));
    assert_eq!(process::kill(pid), Err(Error::NoChild));
    // a child whose parent is gone goes on
    let _ = fs::remove("/test/late");
    assert_eq!(status_of("orphan"), 0);
    let end = time::uptime() + 5_000_000_000;
    while fs::read("/test/late") != Ok(b"I was here".to_vec()) {
        assert!(time::uptime() < end, "the orphan never did its job");
        time::sleep(5).unwrap();
    }
    fs::remove("/test/late").unwrap();
}

fn crashes() {
    for role in [
        "read null",
        "write null",
        "write code",
        "run data",
        "read kernel",
        "jump to kernel",
        "strange address",
        "switch off interrupts",
        "stop the cpu",
        "talk to a port",
        "divide by zero",
        "interrupt",
        "breakpoint",
        "broken stack",
    ] {
        assert_eq!(status_of(role), status::FAULT, "{role}");
    }
    assert_eq!(status_of("stack overflow"), status::STACK_OVERFLOW);
    assert_eq!(status_of("panic"), 101);
}

fn out_of_memory() {
    assert_eq!(status_of("eat memory"), status::OUT_OF_MEMORY);
}

fn clocks() {
    let (start, unix) = (time::uptime(), time::now());
    time::sleep(100).unwrap();
    let took = (time::uptime() - start) / 1_000_000;
    assert!((100..200).contains(&took), "slept {took} ms instead of 100");
    assert!((time::now() - unix).abs_diff(took) < 20);
    assert!(time::now() > 1_700_000_000_000, "what year is it?");
    let date = |ms| time::Date::new(ms).to_string();
    assert_eq!(date(0), "1970-01-01 00:00:00");
    assert_eq!(date(951_782_400_000), "2000-02-29 00:00:00");
    assert_eq!(date(1_798_761_599_999), "2026-12-31 23:59:59");
}

fn sharing() {
    // three that never wait for anything get about the same
    let names = ["/test/1", "/test/2", "/test/3"];
    let pids = names.map(|name| start("count", &[name], [0, 1, 2]));
    // and somebody who does isn't left waiting
    for _ in 0..5 {
        let start = time::uptime();
        time::sleep(10).unwrap();
        let took = (time::uptime() - start) / 1_000_000;
        assert!(took < 60, "woke up after {took} ms");
    }
    pids.iter().for_each(|pid| assert_eq!(process::wait(*pid), Ok(0)));
    let counts = names.map(|name| fs::read_text(name).unwrap().parse::<u64>().unwrap());
    let (least, most) = (counts.iter().min().unwrap(), counts.iter().max().unwrap());
    assert!(least * 2 > *most, "not fair: {counts:?}");
    names.iter().for_each(|name| fs::remove(name).unwrap());
}

fn registers() {
    // the kernel gives everything back but rax, rcx and r11
    unsafe {
        let bad: u64;
        asm!(
            "push rbx", "push rbp",
            "mov rbx, 1", "mov rbp, 2", "mov r12, 3", "mov r13, 4", "mov r14, 5", "mov r15, 6",
            "mov rdi, 7", "mov rsi, 8", "mov rdx, 9", "mov r8, 10", "mov r9, 11", "mov r10, 12",
            "mov rax, {pid}",
            "syscall",
            "sub rbx, 1", "sub rbp, 2", "sub r12, 3", "sub r13, 4", "sub r14, 5", "sub r15, 6",
            "sub rdi, 7", "sub rsi, 8", "sub rdx, 9", "sub r8, 10", "sub r9, 11", "sub r10, 12",
            "or rbx, rbp", "or rbx, r12", "or rbx, r13", "or rbx, r14", "or rbx, r15", "or rbx, rdi",
            "or rbx, rsi", "or rbx, rdx", "or rbx, r8", "or rbx, r9", "or rbx, r10",
            "mov rax, rbx",
            "pop rbp", "pop rbx",
            pid = const rt::call::PID,
            out("rax") bad, out("rcx") _, out("r11") _, out("r12") _, out("r13") _, out("r14") _, out("r15") _,
            out("rdi") _, out("rsi") _, out("rdx") _, out("r8") _, out("r9") _, out("r10") _,
        );
        assert_eq!(bad, 0);
    }
    // nobody else gets into our floating point registers
    let pids = [1, 2, 3].map(|n: u32| start("xmm", &[&n.to_string()], [0, 1, 2]));
    pids.iter().for_each(|pid| assert_eq!(process::wait(*pid), Ok(0)));
}

fn keep_xmm(value: u64) -> i32 {
    let end = time::uptime() + 100_000_000;
    unsafe {
        asm!("movq xmm0, {0}", "movq xmm15, {0}", in(reg) value);
        while time::uptime() < end {
            let (a, b): (u64, u64);
            asm!("movq {0}, xmm0", "movq {1}, xmm15", out(reg) a, out(reg) b);
            if a != value || b != value {
                return 1;
            }
        }
    }
    0
}

fn many() {
    let pids: Vec<u32> = (0..150).map(|i| start("status", &[&(i % 7).to_string()], [0, 1, 2])).collect();
    for (i, pid) in pids.iter().enumerate() {
        assert_eq!(process::wait(*pid), Ok(i as i32 % 7));
    }
}

fn nothing_is_lost() {
    // free memory before and after, without what the disk cache took
    let free = || {
        let text = fs::read_text("/proc/memory").unwrap();
        let number = text.split_whitespace().find_map(|w| w.parse::<u64>().ok());
        number.unwrap_or_else(|| panic!("no number in {text}"))
    };
    let round = || {
        for _ in 0..20 {
            status_of("write null");
            process::wait(start("status", &["0"], [0, 1, 2])).unwrap();
            let _ = sys::pipe().map(|ends| ends.map(sys::close));
        }
    };
    round();
    let before = free();
    (0..5).for_each(|_| round());
    let after = free();
    assert!(before.abs_diff(after) < 200, "{before} KiB free before, {after} after");
}
