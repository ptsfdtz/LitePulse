use crate::wide;
use std::{mem::*, ptr::*, slice};
use windows_sys::Win32::System::Performance::*;

const PDH_FMT_NOCAP100: u32 = 0x8000;
const FORMAT: u32 = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;

// One query owns the counters and collects them at the same instant.
pub(super) struct Query {
    handle: isize,
    buffer: Vec<u64>,
}

impl Query {
    pub(super) fn new() -> Self {
        let mut handle = 0;
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            handle = 0;
        }
        Self {
            handle,
            buffer: Vec::new(),
        }
    }

    pub(super) fn add(&self, path: &str) -> isize {
        let mut counter = 0;
        if self.handle != 0
            && unsafe { PdhAddEnglishCounterW(self.handle, wide(path).as_ptr(), 0, &mut counter) }
                == 0
        {
            counter
        } else {
            0
        }
    }

    pub(super) fn collect(&self) -> bool {
        self.handle != 0 && unsafe { PdhCollectQueryData(self.handle) } == 0
    }

    pub(super) fn value(&self, counter: isize) -> Option<f64> {
        let mut v = unsafe { zeroed() };
        if counter == 0
            || unsafe { PdhGetFormattedCounterValue(counter, FORMAT, null_mut(), &mut v) } != 0
        {
            return None;
        }
        valid_value(&v)
    }

    pub(super) fn array<'a>(
        &'a mut self,
        counter: isize,
        mut visit: impl FnMut(&'a [u16], f64),
    ) -> bool {
        if counter == 0 {
            return false;
        }
        let mut count = 0;
        let mut resized = false;
        loop {
            let mut size = size_of_val(self.buffer.as_slice()) as u32;
            let data = if size == 0 {
                null_mut()
            } else {
                self.buffer.as_mut_ptr().cast()
            };
            let status = unsafe {
                PdhGetFormattedCounterArrayW(counter, FORMAT, &mut size, &mut count, data)
            };
            if status == 0 {
                break;
            }
            if status != PDH_MORE_DATA || resized {
                return false;
            }
            // PDH only guarantees a required size for a zero-length probe.
            if !data.is_null() {
                size = 0;
                if unsafe {
                    PdhGetFormattedCounterArrayW(counter, FORMAT, &mut size, &mut count, null_mut())
                } != PDH_MORE_DATA
                {
                    return false;
                }
            }
            if !(1..=16_777_216).contains(&size) {
                return false;
            }
            self.buffer.resize((size as usize).div_ceil(8) + 512, 0);
            resized = true;
        }
        // PDH returns an array of items followed by their UTF-16 instance names,
        // both stored in this same aligned buffer.
        let bytes = size_of_val(self.buffer.as_slice());
        if count as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() > bytes {
            return false;
        }
        let base = self.buffer.as_ptr();
        let items = unsafe {
            slice::from_raw_parts(base.cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), count as usize)
        };
        let mut found = false;
        for item in items {
            let Some(value) = valid_value(&item.FmtValue) else {
                continue;
            };
            let offset = (item.szName as usize).wrapping_sub(base as usize);
            if offset >= bytes || !offset.is_multiple_of(2) {
                continue;
            }
            let name = unsafe { slice::from_raw_parts(item.szName, (bytes - offset) / 2) };
            if let Some(len) = name.iter().position(|&c| c == 0) {
                visit(&name[..len], value);
                found = true;
            }
        }
        found
    }
}

fn valid_value(v: &PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if v.CStatus > PDH_CSTATUS_NEW_DATA {
        return None;
    }
    let number = unsafe { v.Anonymous.doubleValue };
    (number.is_finite() && number >= 0.).then_some(number)
}

impl Drop for Query {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe { PdhCloseQuery(self.handle) };
        }
    }
}
