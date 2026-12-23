// what we ask the bootloader for. it scans the kernel for the ids below and
// fills in the response pointers before _start runs

use core::ffi::{c_char, CStr};

const COMMON: [u64; 2] = [0xc7b1dd30df4c8b88, 0x0a82e883a194f07b];

#[repr(C)]
pub struct Request<T> {
    id: [u64; 4],
    revision: u64,
    response: *const T,
}

unsafe impl<T> Sync for Request<T> {}

impl<T> Request<T> {
    const fn new(a: u64, b: u64) -> Request<T> {
        Request { id: [COMMON[0], COMMON[1], a, b], revision: 0, response: core::ptr::null() }
    }

    /// None if the bootloader doesn't know this request
    pub fn get(&self) -> Option<&'static T> {
        // volatile, because the compiler can't know that someone else writes this
        unsafe { core::ptr::read_volatile(&self.response).as_ref() }
    }
}

#[repr(C)]
pub struct Marker<const N: usize>([u64; N]);

macro_rules! place {
    ($section:literal, $name:ident: $type:ty = $value:expr) => {
        #[used]
        #[link_section = $section]
        pub static $name: $type = $value;
    };
}

place!(".requests_start_marker", START: Marker<4> =
    Marker([0xf6b8f4b39de7d1ae, 0xfab91a6940fcb9cf, 0x785c6ed015d3e316, 0x181e920a7852b9d9]));
place!(".requests_end_marker", END: Marker<2> = Marker([0xadc0e0531bb10d03, 0x9572709f31764c62]));
place!(".requests", BASE_REVISION: Marker<3> = Marker([0xf9562b2d5c95a6c8, 0x6a7b384944536bdc, 6]));

place!(".requests", HHDM: Request<Hhdm> = Request::new(0x48dcf1cb8ad2b852, 0x63984e959a98244b));
place!(".requests", MEMMAP: Request<Memmap> = Request::new(0x67cf3d9d378a806f, 0xe304acdfc50c3c62));
place!(".requests", FRAMEBUFFER: Request<Framebuffers> = Request::new(0x9d5827dcd881dd75, 0xa3148604f6fab11b));
place!(".requests", RSDP: Request<Rsdp> = Request::new(0xc5e77b6b397e7b43, 0x27637845accdcf3c));
place!(".requests", DATE: Request<Date> = Request::new(0x502746e184c088aa, 0xfbc5ec83e6327893));
place!(".requests", TSC: Request<Tsc> = Request::new(0x10f2ee1d87d195e4, 0xf747a2b78f6ddb31));
place!(".requests", CMDLINE: Request<Cmdline> = Request::new(0x4b161536e598651e, 0xb390ad4a2f1f303a));
place!(".requests", BOOTLOADER: Request<Bootloader> = Request::new(0xf55038d8e2a1202f, 0x279426fcf5f59740));

#[repr(C)]
pub struct Hhdm {
    revision: u64,
    /// all of physical memory can be seen from here on
    pub offset: u64,
}

#[repr(C)]
pub struct Memmap {
    revision: u64,
    count: u64,
    entries: *const &'static Entry,
}

#[repr(C)]
pub struct Entry {
    pub base: u64,
    pub length: u64,
    pub kind: u64,
}

impl Memmap {
    pub fn entries(&self) -> &'static [&'static Entry] {
        if self.count == 0 || self.entries.is_null() {
            return &[];
        }
        unsafe { core::slice::from_raw_parts(self.entries, self.count as usize) }
    }
}

#[repr(C)]
pub struct Framebuffers {
    revision: u64,
    count: u64,
    list: *const &'static Framebuffer,
}

impl Framebuffers {
    pub fn first(&self) -> Option<&'static Framebuffer> {
        if self.count == 0 {
            None
        } else {
            Some(unsafe { *self.list })
        }
    }
}

#[repr(C)]
pub struct Framebuffer {
    pub address: *mut u8,
    pub width: u64,
    pub height: u64,
    /// bytes per line
    pub pitch: u64,
    pub bpp: u16,
    pub model: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

#[repr(C)]
pub struct Rsdp {
    revision: u64,
    pub address: *const u8,
}

#[repr(C)]
pub struct Date {
    revision: u64,
    pub unix: i64,
}

#[repr(C)]
pub struct Tsc {
    revision: u64,
    pub hz: u64,
}

#[repr(C)]
pub struct Cmdline {
    revision: u64,
    text: *const c_char,
}

impl Cmdline {
    pub fn text(&self) -> &'static str {
        string(self.text)
    }
}

#[repr(C)]
pub struct Bootloader {
    revision: u64,
    name: *const c_char,
    version: *const c_char,
}

impl Bootloader {
    pub fn name(&self) -> (&'static str, &'static str) {
        (string(self.name), string(self.version))
    }
}

fn string(s: *const c_char) -> &'static str {
    if s.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(s) }.to_str().unwrap_or("?")
    }
}

/// did we get the protocol version we asked for? limine zeroes the number if so
pub fn supported() -> bool {
    unsafe { core::ptr::read_volatile(&BASE_REVISION.0[2]) == 0 }
}
