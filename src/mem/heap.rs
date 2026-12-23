// Box, Vec and friends. sizes are rounded up to a power of two. small ones come
// from a list of free pieces per size, large ones are whole pages

use super::{frames, PAGE};
use crate::lock::IrqLock;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

/// 16, 32, ... 2048 bytes
const CLASSES: usize = 8;
const SMALLEST: usize = 16;

struct Piece {
    next: *mut Piece,
}

static FREE: IrqLock<[*mut Piece; CLASSES]> = IrqLock::new([null_mut(); CLASSES]);

enum Size {
    Piece(usize),
    Pages(usize),
}

fn size_of(layout: Layout) -> Size {
    // a power of two is aligned to itself, so this takes care of the alignment too
    let size = layout.size().max(layout.align()).max(SMALLEST);
    let class = (size.next_power_of_two() / SMALLEST).trailing_zeros() as usize;
    if class < CLASSES {
        Size::Piece(class)
    } else {
        Size::Pages(frames::order_for(size))
    }
}

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match size_of(layout) {
            Size::Pages(order) => frames::alloc(order).map_or(null_mut(), frames::virt),
            Size::Piece(class) => {
                let mut free = FREE.lock();
                if free[class].is_null() {
                    let Some(page) = frames::alloc(0) else { return null_mut() };
                    let size = SMALLEST << class;
                    for at in (0..PAGE).step_by(size).rev() {
                        let piece = frames::virt(page).add(at) as *mut Piece;
                        (*piece).next = free[class];
                        free[class] = piece;
                    }
                }
                let piece = free[class];
                free[class] = (*piece).next;
                piece as *mut u8
            }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        match size_of(layout) {
            Size::Pages(order) => frames::free(frames::phys(ptr), order),
            Size::Piece(class) => {
                let mut free = FREE.lock();
                let piece = ptr as *mut Piece;
                (*piece).next = free[class];
                free[class] = piece;
            }
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let wanted = Layout::from_size_align_unchecked(new_size, layout.align());
        let same = match (size_of(layout), size_of(wanted)) {
            (Size::Piece(a), Size::Piece(b)) | (Size::Pages(a), Size::Pages(b)) => a == b,
            _ => false,
        };
        if same {
            return ptr;
        }
        let new = self.alloc(wanted);
        if !new.is_null() {
            ptr.copy_to_nonoverlapping(new, layout.size().min(new_size));
            self.dealloc(ptr, layout);
        }
        new
    }
}
