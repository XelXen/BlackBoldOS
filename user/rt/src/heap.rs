//! Memory for Box, Vec and friends. Small pieces come from a list of free ones per
//! size, large ones are pages of their own and go back to the kernel.

use crate::sys;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::{null_mut, slice_from_raw_parts_mut};

const PAGE: usize = 4096;
/// up to here there is a list for every multiple of 16, then for every power of two
const SMALL: usize = 512;
const LARGEST: usize = 64 * 1024;
const LISTS: usize = SMALL / 16 + 7;

struct Piece {
    next: *mut Piece,
}

// programs have a single thread, so nobody else can come in between
static mut FREE: [*mut Piece; LISTS] = [null_mut(); LISTS];
/// fresh memory that was never used, start and end
static mut FRESH: (usize, usize) = (0, 0);
static mut GROW: usize = 256 * 1024;

/// which list, and how large its pieces are. None: too large for all of them
fn list(layout: Layout) -> Option<(usize, usize)> {
    let mut size = layout.size().max(1);
    if layout.align() > 16 {
        size = size.max(layout.align()).max(SMALL + 1); // only the larger ones are aligned
    }
    if size <= SMALL {
        let n = size.div_ceil(16);
        Some((n - 1, n * 16))
    } else if size <= LARGEST {
        let size = size.next_power_of_two();
        Some((SMALL / 16 + (size / SMALL).trailing_zeros() as usize - 1, size))
    } else {
        None
    }
}

unsafe fn fresh(size: usize) -> *mut u8 {
    let align = if size > SMALL { size.min(PAGE) } else { 16 };
    let mut start = FRESH.0.next_multiple_of(align);
    if start + size > FRESH.1 {
        // pages cost nothing until they are touched, so better ask for more next time
        let Ok(more) = sys::map(GROW) else { return null_mut() };
        start = more as usize;
        FRESH.1 = start + GROW;
        GROW = (GROW * 2).min(16 << 20);
    }
    FRESH.0 = start + size;
    start as *mut u8
}

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

unsafe impl GlobalAlloc for Heap {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match list(layout) {
            Some((n, size)) => {
                let piece = FREE[n];
                if piece.is_null() {
                    return fresh(size);
                }
                FREE[n] = (*piece).next;
                piece as *mut u8
            }
            None if layout.align() > PAGE => null_mut(),
            None => sys::map(layout.size()).unwrap_or(null_mut()),
        }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        match list(layout) {
            Some((n, _)) => {
                let piece = ptr as *mut Piece;
                (*piece).next = FREE[n];
                FREE[n] = piece;
            }
            None => {
                let _ = sys::unmap(ptr, layout.size());
            }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = self.alloc(layout);
        if !ptr.is_null() && list(layout).is_some() {
            ptr.write_bytes(0, layout.size()); // the kernel already did the others
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let wanted = Layout::from_size_align_unchecked(size, layout.align());
        let fits = match (list(layout), list(wanted)) {
            (Some(a), Some(b)) => a == b,
            (None, None) => layout.size().div_ceil(PAGE) == size.div_ceil(PAGE),
            _ => false,
        };
        if fits {
            return ptr;
        }
        let new = self.alloc(wanted);
        if !new.is_null() {
            let len = layout.size().min(size);
            (*slice_from_raw_parts_mut(new, len)).copy_from_slice(&*slice_from_raw_parts_mut(ptr, len));
            self.dealloc(ptr, layout);
        }
        new
    }
}
