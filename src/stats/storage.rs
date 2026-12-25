//! Read-only temperature queries on the same volume that supplies the capacity.
use std::{
    mem::{offset_of, size_of},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        BusTypeNvme, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    },
    System::{IO::DeviceIoControl, Ioctl::*},
};

const INTERVAL: Duration = Duration::from_secs(20);
const HEALTH_LOG: u32 = 2; // NVME_LOG_PAGE_HEALTH_INFO
const LOG_SIZE: usize = 512;
const PROTOCOL_HEADER: usize = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
const PROTOCOL_DATA: usize = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();

#[derive(Default)]
pub(super) struct Temperatures {
    cache: [Option<(Instant, Option<f32>)>; 26],
}

impl Temperatures {
    pub(super) fn get(&mut self, mount: &str) -> Option<f32> {
        let [letter, b':'] = mount.trim_end_matches('\\').as_bytes() else {
            return None;
        };
        let letter = letter.to_ascii_uppercase();
        if !letter.is_ascii_uppercase() {
            return None;
        }
        let entry = &mut self.cache[(letter - b'A') as usize];
        if let Some((when, value)) = *entry
            && when.elapsed() < INTERVAL
        {
            return value;
        }
        // Cache failures too, so an unsupported controller isn't polled every second.
        let value = Volume::open(letter as char).and_then(|v| v.temperature());
        *entry = Some((Instant::now(), value));
        value
    }
}

struct Volume(HANDLE);

impl Volume {
    fn open(letter: char) -> Option<Self> {
        let path = crate::wide(&format!(r"\\.\{letter}:"));
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                0, // Metadata access only
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        (handle != INVALID_HANDLE_VALUE).then(|| Self(handle))
    }

    fn query<'a>(&self, property: STORAGE_PROPERTY_ID, out: &'a mut [u8]) -> Option<&'a [u8]> {
        let mut request = [0u32; (PROTOCOL_HEADER + LOG_SIZE) / 4];
        request[0] = property as u32;
        request[1] = PropertyStandardQuery as u32;
        let mut length = size_of::<STORAGE_PROPERTY_QUERY>();
        if property == StorageDeviceProtocolSpecificProperty
            || property == StorageAdapterProtocolSpecificProperty
        {
            // STORAGE_PROPERTY_QUERY.AdditionalParameters starts at byte 8,
            // holding STORAGE_PROTOCOL_SPECIFIC_DATA followed by the log buffer.
            request[2] = ProtocolTypeNvme as u32;
            request[3] = NVMeDataTypeLogPage as u32;
            request[4] = HEALTH_LOG;
            request[6] = PROTOCOL_DATA as u32;
            request[7] = LOG_SIZE as u32;
            length = size_of_val(&request);
        }
        let mut returned = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                request.as_ptr().cast(),
                length as u32,
                out.as_mut_ptr().cast(),
                out.len() as u32,
                &mut returned,
                null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        out.get(..returned as usize)
    }

    fn temperature(&self) -> Option<f32> {
        let mut out = [0u8; 1024];
        if let Some(temp) = self
            .query(StorageDeviceTemperatureProperty, &mut out)
            .and_then(descriptor)
        {
            return Some(temp);
        }
        // Some NVMe drivers return ERROR_IO_DEVICE for the generic temperature
        // descriptor but support the standard SMART / Health Information log.
        let info = self.query(StorageDeviceProperty, &mut out)?;
        if word(info, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType))? != BusTypeNvme as u32 {
            return None;
        }
        [
            StorageDeviceProtocolSpecificProperty,
            StorageAdapterProtocolSpecificProperty,
        ]
        .into_iter()
        .find_map(|property| nvme(self.query(property, &mut out)?))
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn word(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn celsius(value: i32) -> Option<f32> {
    // Excludes the Windows "not reported" sentinel (SHORT_MIN) and invalid
    // NVMe temperatures of zero or 0xffff kelvin.
    (-50..=150).contains(&value).then_some(value as f32)
}

fn descriptor(data: &[u8]) -> Option<f32> {
    const START: usize = offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, TemperatureInfo);
    const STRIDE: usize = size_of::<STORAGE_TEMPERATURE_INFO>();
    if word(data, 0)? < size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() as u32 {
        return None;
    }
    let data = data.get(..word(data, 4)? as usize)?;
    let count = u16::from_le_bytes(data.get(12..14)?.try_into().ok()?) as usize;
    let mut hottest: Option<f32> = None;
    for item in data
        .get(START..START + count * STRIDE)?
        .chunks_exact(STRIDE)
    {
        let index = u16::from_le_bytes([item[0], item[1]]);
        let degrees = i16::from_le_bytes([item[2], item[3]]);
        if let Some(temp) = celsius(degrees as i32) {
            if index == 0 {
                return Some(temp);
            } // Composite device temperature
            hottest = Some(hottest.map_or(temp, |n| n.max(temp)));
        }
    }
    hottest
}

fn nvme(data: &[u8]) -> Option<f32> {
    if word(data, 0)? != PROTOCOL_HEADER as u32 || word(data, 4)? != PROTOCOL_HEADER as u32 {
        return None;
    }
    let protocol =
        data.get(offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData)..)?;
    if word(protocol, 0)? != ProtocolTypeNvme as u32
        || word(protocol, 4)? != NVMeDataTypeLogPage as u32
        || word(protocol, 8)? != HEALTH_LOG
    {
        return None;
    }
    let start = word(protocol, 16)? as usize;
    let length = word(protocol, 20)? as usize;
    if start < PROTOCOL_DATA || length < LOG_SIZE {
        return None;
    }
    let log = protocol.get(start..start.checked_add(length)?)?;
    // Byte 0 is the critical warning bitmap. Bytes 1–2 are composite kelvin.
    celsius(u16::from_le_bytes([log[1], log[2]]) as i32 - 273)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_prefers_composite_and_skips_missing_sensors() {
        let mut data = [0u8; 56];
        data[0] = 40;
        data[4] = 56;
        data[12] = 2;
        data[24] = 1;
        data[26] = 60;
        data[42] = 42;
        assert_eq!(descriptor(&data), Some(42.));
        data[42..44].copy_from_slice(&i16::MIN.to_le_bytes());
        assert_eq!(descriptor(&data), Some(60.));
        data[12] = 3;
        assert_eq!(descriptor(&data), None);
    }

    #[test]
    fn nvme_checks_protocol_bounds_and_kelvin() {
        let mut data = [0u8; 560];
        data[0] = 48;
        data[4] = 48;
        data[8] = 3;
        data[12] = 2;
        data[16] = 2;
        data[24] = 40;
        data[28..32].copy_from_slice(&512u32.to_le_bytes());
        assert_eq!(nvme(&data), None);
        data[49..51].copy_from_slice(&314u16.to_le_bytes());
        assert_eq!(nvme(&data), Some(41.));
        assert_eq!(nvme(&data[..559]), None);
        data[16] = 1;
        assert_eq!(nvme(&data), None);
        data[16] = 2;
        data[24..28].fill(255);
        assert_eq!(nvme(&data), None);
    }

    #[test]
    fn cache_accepts_drive_letters_only_and_retains_misses() {
        let mut temperatures = Temperatures::default();
        temperatures.cache[2] = Some((Instant::now(), Some(42.)));
        temperatures.cache[3] = Some((Instant::now(), None));
        assert_eq!(temperatures.get("c:\\"), Some(42.));
        assert_eq!(temperatures.get("D:"), None);
        assert_eq!(temperatures.get("C:\\Windows"), None);
        assert_eq!(temperatures.get("1:"), None);
    }
}
