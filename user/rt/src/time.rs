//! Clocks and dates

use crate::sys;
use abi::{call, clock};
use core::fmt::{Display, Formatter};

/// nanoseconds since the machine was switched on
pub fn uptime() -> u64 {
    sys::clock(clock::UPTIME)
}

/// milliseconds since 1970
pub fn now() -> u64 {
    sys::clock(clock::UNIX)
}

/// nanoseconds that this program has used the cpu
pub fn cpu() -> u64 {
    sys::clock(clock::CPU)
}

pub fn sleep(ms: u64) -> Result<(), abi::Error> {
    sys::call(call::SLEEP, [ms, 0, 0, 0]).map(|_| ())
}

pub struct Date {
    pub year: u64,
    pub month: u64,
    pub day: u64,
    pub hour: u64,
    pub minute: u64,
    pub second: u64,
}

impl Date {
    /// from milliseconds since 1970
    pub fn new(ms: u64) -> Date {
        let seconds = ms / 1000;
        // counts from the first of march 0000, so the leap day is always at the end
        let days = seconds / 86400 + 719468;
        let era = days / 146097;
        let day_of_era = days % 146097;
        let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month = (5 * day_of_year + 2) / 153;
        Date {
            year: era * 400 + year_of_era + (month >= 10) as u64,
            month: if month < 10 { month + 3 } else { month - 9 },
            day: day_of_year - (153 * month + 2) / 5 + 1,
            hour: seconds / 3600 % 24,
            minute: seconds / 60 % 60,
            second: seconds % 60,
        }
    }
}

impl Display for Date {
    fn fmt(&self, f: &mut Formatter) -> core::fmt::Result {
        let Date { year, month, day, hour, minute, second } = self;
        write!(f, "{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
    }
}
