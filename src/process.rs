// programs, and who runs when. the scheduler has its own stack, the one from
// boot. it switches to the kernel stack of a program and gets the cpu back when
// the timer ticks, or when the program has to wait for something

use crate::files::{self, File};
use crate::idt::Frame;
use crate::mem::space::{Fault, Space};
use crate::mem::{paging, PAGE};
use crate::{cpu, elf, gdt, idt, shell, time, tty};
use abi::{status, Error};
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::arch::asm;
use core::fmt::Write;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// the parent of the shell. has no pid, but wants to know how it ends
const KERNEL: u32 = u32::MAX;

/// registers of the floating point unit
#[repr(C, align(16))]
struct Fpu([u8; 512]);

enum State {
    Ready,
    /// until this gives true
    Waiting(*const dyn Fn() -> bool),
    Ended(i32),
}

pub struct Process {
    pub pid: u32,
    /// 0 if nobody cares how it ends
    parent: u32,
    pub group: u32,
    pub name: String,
    pub space: Space,
    pub files: Vec<Option<Rc<File>>>,
    pub dir: String,
    /// where ctrl-c leaves a 1 for the program, or 0 if it should end instead
    pub on_interrupt: u64,
    pub cpu_time: u64,
    state: State,
    /// top of the kernel stack, and where it was when the program last stopped
    stack: u64,
    sp: u64,
    fpu: Box<Fpu>,
    /// it has to end as soon as it is out of the kernel
    end: Option<i32>,
}

// interrupt handlers stay away from all of this, and nothing else can come in
// between: the kernel is never preempted, and there is only one cpu
static mut TABLE: Table = Vec::new();
static mut CURRENT: *mut Process = null_mut();
static mut SCHEDULER: u64 = 0;
static mut NEXT_PID: u32 = 1;
/// the one that talks to the user
static mut SHELL: u32 = 0;

/// boxed, because pointers to a process have to survive changes of the table
#[allow(clippy::vec_box)]
type Table = Vec<Box<Process>>;

fn table() -> &'static mut Table {
    let table = &raw mut TABLE;
    unsafe { &mut *table }
}

fn find(pid: u32) -> Option<&'static mut Box<Process>> {
    table().iter_mut().find(|p| p.pid == pid)
}

pub fn current() -> Option<&'static mut Process> {
    unsafe { CURRENT.as_mut() }
}

/// for syscalls, there is always one then
pub fn me() -> &'static mut Process {
    current().expect("no program is running")
}

impl Drop for Process {
    fn drop(&mut self) {
        paging::free_stack(self.stack);
    }
}

/// saves the registers that a function has to keep, swaps the stacks
#[unsafe(naked)]
extern "C" fn switch(save: *mut u64, to: u64) {
    core::arch::naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
    );
}

/// start a program. `args` ends every argument with a zero byte
pub fn spawn(
    path: &str,
    args: &[u8],
    files: [Rc<File>; 3],
    dir: String,
    group: Option<u32>,
) -> Result<u32, Error> {
    let program = files::read_all(path)?;
    let mut space = Space::new()?;
    let start = elf::load(&mut space, &program)?;
    drop(program);
    // the arguments wait at the top of its stack
    let args_at = (space.stack_top() - args.len() as u64) & !15;
    space.write(args_at, args)?;

    let stack = paging::new_stack().ok_or(Error::NoMemory)?;
    // looks as if it had been interrupted right before its first instruction
    let frame = Frame {
        rip: start,
        cs: gdt::USER_CODE as u64,
        ss: gdt::USER_DATA as u64,
        flags: 0x202,
        rsp: args_at - 8,
        rdi: args_at,
        rsi: args.len() as u64,
        ..Frame::default()
    };
    let sp = unsafe {
        let frame_at = (stack as *mut Frame).sub(1);
        frame_at.write(frame);
        let sp = (frame_at as *mut [u64; 7]).sub(1);
        sp.write([0, 0, 0, 0, 0, 0, idt::trap_return as *const () as u64]);
        sp as u64
    };
    let mut fpu = Box::new(Fpu([0; 512]));
    fpu.0[0..2].copy_from_slice(&0x037Fu16.to_le_bytes());
    fpu.0[24..28].copy_from_slice(&0x1F80u32.to_le_bytes());

    let pid = unsafe {
        NEXT_PID += 1;
        NEXT_PID - 1
    };
    let name = args.split(|b| *b == 0).next().unwrap_or(b"?");
    table().push(Box::new(Process {
        pid,
        parent: current().map_or(0, |p| p.pid),
        group: group.unwrap_or(pid),
        name: String::from_utf8_lossy(name).into_owned(),
        space,
        files: files.into_iter().map(Some).collect(),
        dir,
        on_interrupt: 0,
        cpu_time: 0,
        state: State::Ready,
        stack,
        sp,
        fpu,
        end: None,
    }));
    Ok(pid)
}

// ---- who runs when ----

/// hand the cpu to the scheduler, interrupts are off. comes back when it is our turn again
fn give_up() {
    unsafe { switch(&mut (*CURRENT).sp, SCHEDULER) };
}

/// the timer ticked during a syscall, the turn is over as soon as that is done
static OVERDUE: AtomicBool = AtomicBool::new(false);

/// the timer ticked. `user`: the program itself was running, not the kernel for it
pub fn tick(user: bool) {
    if user {
        give_up();
    } else {
        OVERDUE.store(true, Relaxed);
    }
}

/// a syscall is done, interrupts are off
pub fn end_of_call() {
    if OVERDUE.load(Relaxed) {
        give_up();
    }
}

fn can_run(p: &mut Process) -> bool {
    match p.state {
        State::Ready => true,
        State::Waiting(ready) => p.end.is_some() || p.interrupted() || unsafe { (*ready)() },
        State::Ended(_) => false,
    }
}

/// the scheduler, on the boot stack until the machine is switched off
pub fn run() -> ! {
    let mut last = 0;
    loop {
        keep_a_shell();
        crate::housekeeping();
        cpu::set_interrupts(false);
        // the one after the last one, so that everybody gets a turn. but who has to end
        // goes first, nobody should see it any more
        let next = {
            let mut able = table().iter_mut().filter_map(|p| can_run(p).then_some(p.pid));
            let first = able.next();
            match first {
                Some(pid) if pid <= last => able.find(|&pid| pid > last).or(first),
                _ => first,
            }
        };
        let doomed = table().iter().find(|p| p.end.is_some() && !matches!(p.state, State::Ended(_)));
        let Some(pid) = doomed.map(|p| p.pid).or(next) else {
            // checked with interrupts off, so whatever comes now ends the sleep
            cpu::sleep();
            continue;
        };
        last = pid;
        let p: *mut Process = &mut **find(pid).unwrap();
        unsafe {
            (*p).space.activate();
            gdt::set_kernel_stack((*p).stack);
            idt::KERNEL_STACK = (*p).stack;
            CURRENT = p;
            OVERDUE.store(false, Relaxed);
            let start = time::now();
            asm!("fxrstor [{}]", in(reg) &(*p).fpu.0);
            switch(&raw mut SCHEDULER, (*p).sp);
            asm!("fxsave [{}]", in(reg) &mut (*p).fpu.0);
            (*p).cpu_time += time::now() - start;
            CURRENT = null_mut();
        }
        cpu::set_interrupts(true);
        // nobody will ask how it went
        table().retain(|p| p.parent != 0 || !matches!(p.state, State::Ended(_)));
    }
}

/// there is always one shell that talks to the user, its end only means a new one
fn keep_a_shell() {
    static mut STARTED: u64 = 0;
    static mut FAILED: u32 = 0;
    unsafe {
        let status = match find(SHELL).map(|p| &p.state) {
            Some(State::Ended(status)) => *status,
            Some(_) => return,
            None => 0,
        };
        table().retain(|p| p.pid != SHELL);
        if let Some(reason) = status::describe(status) {
            println!("sh: {reason}");
        }
        // one that ends right away would only do it again
        let short = time::now() - STARTED < 1_000_000_000;
        FAILED = if status != 0 && short { FAILED + 1 } else { 0 };
        STARTED = time::now();
        match start_shell() {
            Ok(pid) if FAILED < 3 => SHELL = pid,
            result => {
                let reason = result.err().map_or("it keeps failing".into(), |e| format!("{e}"));
                println!("can't start /bin/sh: {reason}. here is the rescue shell");
                table().clear();
                tty::set_raw(false);
                tty::set_foreground(0);
                shell::run()
            }
        }
    }
}

fn start_shell() -> Result<u32, Error> {
    let terminal = Rc::new(File::Terminal);
    let files = [terminal.clone(), terminal.clone(), terminal];
    let pid = spawn("/bin/sh", b"sh\0", files, "/home".into(), None)?;
    find(pid).unwrap().parent = KERNEL;
    tty::set_raw(false);
    tty::set_foreground(pid);
    Ok(pid)
}

/// sleep until `ready` says yes. an error means that something else came first:
/// ctrl-c, or the program has to end
pub fn wait(ready: impl Fn() -> bool) -> Result<(), Error> {
    let Some(p) = current() else {
        // the rescue shell, there is nobody else who could run
        loop {
            crate::housekeeping();
            if tty::INTERRUPT.swap(false, Relaxed) {
                return Err(Error::Interrupted);
            }
            cpu::set_interrupts(false);
            if ready() {
                cpu::set_interrupts(true);
                return Ok(());
            }
            cpu::sleep();
        }
    };
    let ready: &dyn Fn() -> bool = &ready;
    loop {
        if ready() {
            return Ok(());
        }
        if p.end.is_some() || p.interrupted() {
            return Err(Error::Interrupted);
        }
        cpu::set_interrupts(false);
        // it lives on our stack, and we don't leave here before the scheduler is done with it
        p.state = State::Waiting(unsafe {
            core::mem::transmute::<&dyn Fn() -> bool, *const dyn Fn() -> bool>(ready)
        });
        give_up();
        p.state = State::Ready;
        cpu::set_interrupts(true);
    }
}

// ---- how programs end ----

impl Process {
    /// did ctrl-c leave its mark, and the program didn't look yet?
    fn interrupted(&mut self) -> bool {
        let mut flag = [0u8; 4];
        self.on_interrupt != 0 && self.space.read(self.on_interrupt, &mut flag).is_ok() && flag != [0; 4]
    }
}

pub fn exit(status: i32) -> ! {
    let p = me();
    // closing a file can take a moment, like the last write to a disk
    p.files.clear();
    let pid = p.pid;
    table().retain_mut(|child| {
        if child.parent == pid {
            child.parent = 0;
        }
        !(child.parent == 0 && matches!(child.state, State::Ended(_)))
    });
    cpu::set_interrupts(false);
    p.state = State::Ended(status);
    give_up();
    unreachable!("a program came back from the dead");
}

/// the last thing before going back to a program
pub fn check_end() {
    if let Some(status) = me().end {
        cpu::set_interrupts(true);
        exit(status);
    }
}

/// ctrl-c for the programs in front
pub fn interrupt(group: u32) {
    for p in table().iter_mut().filter(|p| p.group == group) {
        if p.on_interrupt == 0 || p.space.write(p.on_interrupt, &1u32.to_le_bytes()).is_err() {
            p.end = Some(status::INTERRUPTED);
        }
    }
}

/// ctrl-\, but the shell is safe from it
pub fn end_group(group: u32) {
    for p in table().iter_mut().filter(|p| p.group == group && p.pid != unsafe { SHELL }) {
        p.end = Some(status::KILLED);
    }
}

pub fn kill(pid: u32) -> Result<(), Error> {
    let p = find(pid).filter(|p| !matches!(p.state, State::Ended(_)));
    p.ok_or(Error::NoChild)?.end = Some(status::KILLED);
    OVERDUE.store(true, Relaxed); // so that it is gone when this call returns
    Ok(())
}

/// wait for a child to end, 0 means any. gives (0, 0) if none did and we shouldn't wait
pub fn wait_for_child(pid: u32, block: bool) -> Result<(u32, i32), Error> {
    let me = me().pid;
    let mine = |p: &Process| p.parent == me && (pid == 0 || p.pid == pid);
    let ended = || table().iter().position(|p| mine(p) && matches!(p.state, State::Ended(_)));
    if !table().iter().any(|p| mine(p)) {
        return Err(Error::NoChild);
    }
    if block {
        wait(|| ended().is_some())?;
    }
    let Some(i) = ended() else { return Ok((0, 0)) };
    let child = table().remove(i);
    let State::Ended(status) = child.state else { unreachable!() };
    Ok((child.pid, status))
}

/// a program did something that the cpu didn't like
pub fn exception(vector: u8, frame: &Frame) {
    let p = me();
    let addr = cpu::cr2();
    let status = match vector {
        14 => match p.space.fault(addr, frame.error & 2 != 0) {
            Fault::Fixed => return,
            Fault::OutOfMemory => status::OUT_OF_MEMORY,
            Fault::StackOverflow => status::STACK_OVERFLOW,
            Fault::Forbidden => status::FAULT,
        },
        _ => status::FAULT,
    };
    log!("{} ({}): {}\n{}", p.name, p.pid, idt::describe(vector, frame, addr), idt::Registers(frame));
    cpu::set_interrupts(true);
    exit(status)
}

pub fn describe() -> String {
    let mut out = String::from("  pid parent group      memory        cpu  state    name\n");
    for p in table().iter() {
        let state = match p.state {
            State::Ready => "running",
            State::Waiting(_) => "waiting",
            State::Ended(_) => "ended",
        };
        let (memory, cpu) = (p.space.pages * PAGE / 1024, p.cpu_time / 1_000_000);
        let parent = if p.parent == KERNEL { 0 } else { p.parent };
        let (pid, group, name) = (p.pid, p.group, &p.name);
        let _ = writeln!(out, "{pid:5} {parent:6} {group:5} {memory:7} KiB {cpu:7} ms  {state:8} {name}");
    }
    out
}

/// room for one more in the list of open files
pub fn new_file(file: File) -> Result<u64, Error> {
    let files = &mut me().files;
    let slot = files.iter().position(|f| f.is_none()).unwrap_or(files.len());
    if slot >= 256 {
        return Err(Error::TooManyFiles);
    }
    if slot == files.len() {
        files.push(None);
    }
    files[slot] = Some(Rc::new(file));
    Ok(slot as u64)
}
