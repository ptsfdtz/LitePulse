//! Read-only consumer of RTSSSharedMemory.h v2. No hook or OSD writes.
use crate::wide;
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::{Memory::*, SystemInformation::GetTickCount},
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

pub(super) fn sample() -> (Option<f32>, Option<f32>) {
    unsafe {
        let foreground = GetForegroundWindow();
        let mut pid = 0;
        if foreground.is_null() || GetWindowThreadProcessId(foreground, &mut pid) == 0 {
            return (None, None);
        }
        let mapping = OpenFileMappingW(FILE_MAP_READ, 0, wide("RTSSSharedMemoryV2").as_ptr());
        if mapping.is_null() {
            return (None, None);
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return (None, None);
        }
        let mut region = std::mem::zeroed::<MEMORY_BASIC_INFORMATION>();
        let mut result = None;
        if VirtualQuery(
            view.Value,
            &mut region,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        ) != 0
            && region.State == MEM_COMMIT
            && region.Protect == PAGE_READONLY
        {
            // The writer can update the mapping at any time. Only read aligned
            // DWORDs from the mapped region, without borrowing it as a slice.
            result = parse(pid, GetTickCount(), region.RegionSize, |offset| {
                if !offset.is_multiple_of(4) || offset.checked_add(4)? > region.RegionSize {
                    return None;
                }
                Some(view.Value.byte_add(offset).cast::<u32>().read_volatile())
            });
        }
        UnmapViewOfFile(view);
        if foreground != GetForegroundWindow() {
            return (None, None);
        }
        result.map(|(fps, ms)| (Some(fps), ms)).unwrap_or_default()
    }
}

fn parse(
    pid: u32,
    now: u32,
    size: usize,
    word: impl Fn(usize) -> Option<u32>,
) -> Option<(f32, Option<f32>)> {
    // RTSS_SHARED_MEMORY and RTSS_SHARED_MEMORY_APP_ENTRY in the SDK:
    // https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/source/CapFrameX.RTSSInterface/Include/RTSSSharedMemory.h#L310-L449
    const SIGNATURE: u32 = u32::from_be_bytes(*b"RTSS");
    if pid == 0 || word(0)? != SIGNATURE || word(4)? >> 16 != 2 {
        return None;
    }
    let stride = word(8)? as usize;
    let base = word(12)? as usize;
    let count = word(16)? as usize;
    if base < 36
        || stride < 284
        || count > 1024
        || base.checked_add(count.checked_mul(stride)?)? > size
    {
        return None;
    }
    for i in 0..count {
        let entry = base + stride * i;
        if word(entry)? != pid {
            continue;
        }
        // PID, char[MAX_PATH], flags, then the four frame counters. Time
        // boundaries are 32-bit ticks in ms. The last frame is in µs.
        let start = word(entry + 268)?;
        let end = word(entry + 272)?;
        let frames = word(entry + 276)?;
        let micros = word(entry + 280)?;
        let elapsed = end.wrapping_sub(start);
        if start == 0
            || frames == 0
            || !(1..=10_000).contains(&elapsed)
            || frames > elapsed * 1000
            || now.wrapping_sub(end) > 3000
            || word(entry)? != pid
            || word(entry + 268)? != start
            || word(entry + 272)? != end
            || word(0)? != SIGNATURE
        {
            return None;
        }
        let fps = frames as f32 * 1000. / elapsed as f32;
        let ms = (1..=10_000_000)
            .contains(&micros)
            .then_some(micros as f32 / 1000.);
        return Some((fps, ms));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> [u32; 160] {
        let mut data = [0; 160];
        data[..5].copy_from_slice(&[0x52545353, 0x20014, 288, 64, 2]);
        data[16] = 7;
        data[88] = 42;
        data[155..159].copy_from_slice(&[800, 1800, 60, 16500]);
        data
    }

    fn read(data: &[u32], now: u32) -> Option<(f32, Option<f32>)> {
        parse(42, now, std::mem::size_of_val(data), |i| {
            data.get(i / 4).copied()
        })
    }

    #[test]
    fn reads_only_the_foreground_process_and_handles_tick_wrap() {
        let mut data = fixture();
        assert_eq!(read(&data, 1820), Some((60., Some(16.5))));
        data[155..159].copy_from_slice(&[u32::MAX - 499, 500, 90, 0]);
        assert_eq!(read(&data, 510), Some((90., None)));
        data[88] = 123;
        assert_eq!(read(&data, 510), None);
    }

    #[test]
    fn rejects_stale_or_invalid_mappings() {
        let data = fixture();
        assert_eq!(read(&data, 5000), None);
        assert_eq!(read(&data[..158], 1820), None);
        for (index, value) in [
            (0, 0xdead),
            (1, 0x10000),
            (2, 24),
            (3, u32::MAX),
            (4, u32::MAX),
            (155, 1800),
            (157, u32::MAX),
        ] {
            let mut bad = data;
            bad[index] = value;
            assert_eq!(read(&bad, 1820), None);
        }
    }
}
