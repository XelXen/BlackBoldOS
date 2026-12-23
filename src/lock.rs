// there is one cpu and the kernel is never preempted, so a lock that is already
// taken would stay taken forever. that is a bug, and it says so instead of hanging

use crate::cpu;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// IRQ: interrupt handlers use this one too, so they stay out while it is held
pub struct Lock<T, const IRQ: bool = false> {
    taken: AtomicBool,
    value: UnsafeCell<T>,
}

pub type IrqLock<T> = Lock<T, true>;

unsafe impl<T, const IRQ: bool> Sync for Lock<T, IRQ> {}

impl<T, const IRQ: bool> Lock<T, IRQ> {
    pub const fn new(value: T) -> Self {
        Lock { taken: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    #[track_caller]
    pub fn lock(&self) -> Guard<'_, T, IRQ> {
        let restore = IRQ && cpu::interrupts_on();
        if IRQ {
            cpu::set_interrupts(false);
        }
        if self.taken.swap(true, Relaxed) {
            panic!("this lock is already taken");
        }
        Guard { lock: self, restore }
    }

    /// take it no matter what, only for the last words of a panic
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn force(&self) -> &mut T {
        &mut *self.value.get()
    }
}

pub struct Guard<'a, T, const IRQ: bool> {
    lock: &'a Lock<T, IRQ>,
    restore: bool,
}

impl<T, const IRQ: bool> Deref for Guard<'_, T, IRQ> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.value.get() }
    }
}

impl<T, const IRQ: bool> DerefMut for Guard<'_, T, IRQ> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T, const IRQ: bool> Drop for Guard<'_, T, IRQ> {
    fn drop(&mut self) {
        self.lock.taken.store(false, Relaxed);
        if self.restore {
            cpu::set_interrupts(true);
        }
    }
}
