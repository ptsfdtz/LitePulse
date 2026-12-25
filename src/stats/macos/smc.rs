//! Read-only fan telemetry. The AppleSMC interface is undocumented. Follow
//! sysinfo's macOS SMC layout and the FNum/FxAc keys used by exelban/stats.
use super::IoObject;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32,
        selector: u32,
        input: *const Packet,
        input_size: usize,
        output: *mut Packet,
        output_size: *mut usize,
    ) -> i32;
}

// SMCKeyData_t. Include the unused version, power limits and padding so every
// byte passed to the driver is initialized, on both Intel and Apple Silicon.
#[repr(C)]
#[derive(Default)]
struct Packet {
    key: u32,
    version_and_limits: [u8; 24],
    size: u32,
    kind: u32,
    attributes: [u8; 4],
    result: u8,
    status: u8,
    command: u8,
    reserved: u8,
    index: u32,
    bytes: [u8; 32],
}

enum Read {
    Info,
    Bytes(u32),
}

struct Connection(u32);

impl Drop for Connection {
    fn drop(&mut self) {
        unsafe { IOServiceClose(self.0) };
    }
}

impl Connection {
    fn open() -> Option<Self> {
        let service = IoObject::matching(c"AppleSMC").next()?;
        let mut port = 0;
        #[allow(deprecated)]
        let result = unsafe { IOServiceOpen(service.0, libc::mach_task_self(), 0, &mut port) };
        (result == 0 && port != 0).then(|| Self(port))
    }

    fn read(&self, key: [u8; 4], request: Read) -> Option<Packet> {
        let (command, size) = match request {
            Read::Info => (9, 0),
            Read::Bytes(size @ 1..=4) => (5, size),
            _ => return None,
        };
        let input = Packet {
            key: u32::from_be_bytes(key),
            command,
            size,
            ..Packet::default()
        };
        let mut output = Packet::default();
        let mut len = size_of::<Packet>();
        // Selector 2 takes one SMCKeyData_t in each direction.
        let result = unsafe {
            IOConnectCallStructMethod(
                self.0,
                2,
                &input,
                size_of::<Packet>(),
                &mut output,
                &mut len,
            )
        };
        (result == 0 && len == size_of::<Packet>() && output.result == 0).then_some(output)
    }
}

struct Fan {
    key: [u8; 4],
    size: u32,
}

impl Fan {
    fn from_info(key: [u8; 4], info: Packet) -> Option<Self> {
        let size = info.size;
        match (&info.kind.to_be_bytes(), size) {
            (b"fpe2", 2) | (b"flt ", 4) => Some(Self { key, size }),
            _ => None,
        }
    }

    fn rpm(&self, data: &Packet) -> Option<f32> {
        let [a, b, c, d, ..] = data.bytes;
        let rpm = match self.size {
            2 => f32::from(u16::from_be_bytes([a, b])) / 4.,
            4 => f32::from_le_bytes([a, b, c, d]),
            _ => return None,
        };
        // A fan can be stopped. Reject non-finite values and all-ones fpe2.
        (rpm == 0. || (1.0..=16_383.).contains(&rpm)).then_some(rpm)
    }
}

pub(super) struct Fans {
    connection: Connection,
    channels: Vec<Fan>,
}

impl Fans {
    pub(super) fn open() -> Option<Self> {
        let connection = Connection::open()?;
        let info = connection.read(*b"FNum", Read::Info)?;
        if info.kind.to_be_bytes() != *b"ui8 " || info.size != 1 {
            return None;
        }
        let count = connection.read(*b"FNum", Read::Bytes(1))?.bytes[0];
        if !(1..=10).contains(&count) {
            return None;
        }
        let channels: Vec<_> = (0..count)
            .filter_map(|i| {
                let key = [b'F', b'0' + i, b'A', b'c'];
                Fan::from_info(key, connection.read(key, Read::Info)?)
            })
            .collect();
        (!channels.is_empty()).then_some(Self {
            connection,
            channels,
        })
    }

    pub(super) fn rpm(&self) -> Option<f32> {
        self.channels
            .iter()
            .filter_map(|fan| fan.rpm(&self.connection.read(fan.key, Read::Bytes(fan.size))?))
            .reduce(f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smc_packet_matches_driver_layout() {
        assert_eq!(size_of::<Packet>(), 80);
        assert_eq!(std::mem::offset_of!(Packet, size), 28);
        assert_eq!(std::mem::offset_of!(Packet, result), 40);
        assert_eq!(std::mem::offset_of!(Packet, command), 42);
        assert_eq!(std::mem::offset_of!(Packet, bytes), 48);
    }

    #[test]
    fn fan_readings_require_known_type_size_and_valid_rpm() {
        let fan = |kind, size| {
            Fan::from_info(
                *b"F0Ac",
                Packet {
                    kind: u32::from_be_bytes(kind),
                    size,
                    ..Packet::default()
                },
            )
        };
        assert!(fan(*b"fpe2", 4).is_none());
        assert!(fan(*b"ui16", 2).is_none());
        let fixed = fan(*b"fpe2", 2).unwrap();
        let float = fan(*b"flt ", 4).unwrap();
        let mut data = Packet::default();
        assert_eq!(fixed.rpm(&data), Some(0.));
        data.bytes[..2].copy_from_slice(&6201u16.to_be_bytes());
        assert_eq!(fixed.rpm(&data), Some(1550.25));
        data.bytes.fill(255);
        assert_eq!(fixed.rpm(&data), None);
        assert_eq!(float.rpm(&data), None);
        for value in [-1.0_f32, 65535., f32::INFINITY] {
            data.bytes[..4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(float.rpm(&data), None);
        }
        data.bytes[..4].copy_from_slice(&2183.75_f32.to_le_bytes());
        assert_eq!(float.rpm(&data), Some(2183.75));
    }
}
