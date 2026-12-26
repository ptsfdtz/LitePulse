//! Manual sensor assignments, named headers and model-specific fan inference.
use super::sensors::{Scan, Source};
use crate::stats::Readings;
use std::{
    fs,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Cpu,
    Gpu,
    Case,
    Board,
}

#[derive(Clone)]
pub(super) struct Channel {
    pub id: String,
    pub source: Source,
    pub label: String,
    pub rpm: f32,
}

#[derive(Clone)]
pub(super) struct Temperature {
    pub id: String,
    pub value: f32,
}

// Preserve existing fan identifiers. A controller may reuse a channel number
// for a temperature, so give temperatures their own namespace in fans.ini.
const TEMP_PREFIX: &str = "temp:";

pub(super) fn temperature_id(id: &str) -> String {
    format!("{TEMP_PREFIX}{id}")
}

pub(crate) fn roles(id: &str) -> &'static [Role] {
    if id.is_empty() || id == TEMP_PREFIX || id.chars().any(char::is_control) {
        &[]
    } else if id.starts_with(TEMP_PREFIX) {
        &[Role::Board]
    } else {
        &[Role::Cpu, Role::Gpu, Role::Case]
    }
}

// The NCT6798D reports SYSFANIN first and CPUFANIN second. This is the
// controller's convention, not a guarantee of the physical board wiring.
// https://cgit.freebsd.org/src/commit/?id=9c650fb537d53ec396fc8537b2de403553ae3d02
const SYS_HEADER: &str = "/lpc/nct6798d/0/fan/0";
const CPU_HEADER: &str = "/lpc/nct6798d/0/fan/1";

fn uses_tuf_headers(vendor: &str, model: &str) -> bool {
    (vendor.eq_ignore_ascii_case("ASUSTeK COMPUTER INC.") || vendor.eq_ignore_ascii_case("ASUS"))
        && model.eq_ignore_ascii_case("TUF GAMING B550M-PLUS (WI-FI)")
}

static TUF_HEADERS: LazyLock<bool> = LazyLock::new(|| {
    uses_tuf_headers(
        &super::firmware("BaseBoardManufacturer"),
        &super::firmware("BaseBoardProduct"),
    )
});

// Store sensor identifiers rather than row numbers, which can change between
// samples as devices appear and disappear. A channel can only have one role.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Assignments {
    cpu: Option<String>,
    gpu: Option<String>,
    case: Option<String>,
    board: Option<String>,
}

impl Assignments {
    pub(crate) fn role(&self, id: &str) -> Option<Role> {
        if self.cpu.as_deref() == Some(id) {
            Some(Role::Cpu)
        } else if self.gpu.as_deref() == Some(id) {
            Some(Role::Gpu)
        } else if self.case.as_deref() == Some(id) {
            Some(Role::Case)
        } else if self.board.as_deref() == Some(id) {
            Some(Role::Board)
        } else {
            None
        }
    }

    pub(crate) fn automatic(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn gpu_selected(&self) -> bool {
        self.gpu.is_some()
    }

    // Clicking a selected role releases just that role. Reset also releases
    // stored IDs that are no longer present in the current sensor frame.
    fn choose(&mut self, choice: Option<(&str, Role)>) {
        if let Some((id, role)) = choice {
            self.set(id, (self.role(id) != Some(role)).then_some(role));
        } else {
            *self = Self::default();
        }
    }

    fn set(&mut self, id: &str, role: Option<Role>) {
        if role.is_some_and(|role| !roles(id).contains(&role)) {
            return;
        }
        match self.role(id) {
            Some(Role::Cpu) => self.cpu = None,
            Some(Role::Gpu) => self.gpu = None,
            Some(Role::Case) => self.case = None,
            Some(Role::Board) => self.board = None,
            None => {}
        }
        match role {
            Some(Role::Cpu) => self.cpu = Some(id.to_owned()),
            Some(Role::Gpu) => self.gpu = Some(id.to_owned()),
            Some(Role::Case) => self.case = Some(id.to_owned()),
            Some(Role::Board) => self.board = Some(id.to_owned()),
            None => {}
        }
    }

    fn decode(text: &str) -> Self {
        let mut result = Self::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("cpu", id)) => result.set(id, Some(Role::Cpu)),
                Some(("gpu", id)) => result.set(id, Some(Role::Gpu)),
                Some(("case", id)) => result.set(id, Some(Role::Case)),
                Some(("board", id)) => result.set(id, Some(Role::Board)),
                _ => {}
            }
        }
        result
    }

    fn encode(&self) -> String {
        format!(
            "cpu={}\ncase={}\ngpu={}\nboard={}\n",
            self.cpu.as_deref().unwrap_or_default(),
            self.case.as_deref().unwrap_or_default(),
            self.gpu.as_deref().unwrap_or_default(),
            self.board.as_deref().unwrap_or_default()
        )
    }

    fn apply(&self, readings: &mut Readings, channels: &[Channel], temperatures: &[Temperature]) {
        let mut automatic = Scan::default();
        let mut selected = Readings::default();
        for channel in channels {
            if !(0.0..65535.).contains(&channel.rpm) {
                continue;
            }
            match self.role(&channel.id) {
                Some(Role::Cpu) => selected.cpu_fan = Some(channel.rpm),
                Some(Role::Gpu) => selected.gpu_fan = Some(channel.rpm),
                Some(Role::Case) => selected.system_fan = Some(channel.rpm),
                Some(Role::Board) => continue,
                None => automatic.record(channel.source, "Fan", &channel.label, channel.rpm),
            }
        }
        if let Some(id) = &self.board {
            selected.system_temp = temperatures
                .iter()
                .find(|t| t.id == *id && t.value > 0. && t.value <= 150.)
                .map(|t| t.value);
        }
        readings.supplement(automatic.finish());
        self.override_selected(readings, &selected);
    }

    // Keep the same precedence when the sensor worker's sample is combined
    // with native readings. A missing selection stays unavailable until its
    // ID reappears, even if a different source offers the same metric.
    fn override_selected(&self, readings: &mut Readings, selected: &Readings) {
        if self.cpu.is_some() {
            readings.cpu_fan = selected.cpu_fan;
        }
        if self.gpu.is_some() {
            readings.gpu_fan = selected.gpu_fan;
        }
        if self.case.is_some() {
            readings.system_fan = selected.system_fan;
        }
        if self.cpu.is_some() || self.gpu.is_some() || self.case.is_some() {
            readings.dual_fan_mean = None;
        }
        if self.board.is_some() {
            readings.system_temp = selected.system_temp;
            readings.board_near = None;
        }
    }

    // Use only the original, unassigned controller channels. Never promote a
    // different fan if one stops or goes missing, and never persist a guess.
    fn infer_tuf(&self, readings: &mut Readings, channels: &[Channel]) {
        for fan in channels {
            if fan.source != Source::Board
                || self.role(&fan.id).is_some()
                || !(0.0..65535.).contains(&fan.rpm)
            {
                continue;
            }
            match (fan.id.as_str(), fan.label.as_str()) {
                (CPU_HEADER, "fan #2") if self.cpu.is_none() && readings.cpu_fan.is_none() => {
                    readings.cpu_fan = Some(fan.rpm);
                }
                (SYS_HEADER, "fan #1") if self.case.is_none() && readings.system_fan.is_none() => {
                    readings.system_fan = Some(fan.rpm);
                }
                _ => {}
            }
        }
    }
}

fn path() -> PathBuf {
    crate::desktop::config_path().with_file_name("fans.ini")
}

static ASSIGNMENTS: LazyLock<Mutex<Assignments>> = LazyLock::new(|| {
    Mutex::new(Assignments::decode(
        &fs::read_to_string(path()).unwrap_or_default(),
    ))
});

pub(crate) fn assignments() -> Assignments {
    ASSIGNMENTS.lock().unwrap().clone()
}

pub(crate) fn merge(readings: &mut Readings, extra: Readings) {
    readings.supplement(extra);
    ASSIGNMENTS
        .lock()
        .unwrap()
        .override_selected(readings, &extra);
}

pub(crate) fn choose(choice: Option<(&str, Role)>, test: bool) {
    let mut assignments = ASSIGNMENTS.lock().unwrap();
    assignments.choose(choice);
    if !test {
        let file = path();
        if let Some(dir) = file.parent()
            && fs::create_dir_all(dir).is_ok()
        {
            let _ = fs::write(file, assignments.encode());
        }
    }
}

pub(super) fn apply(readings: &mut Readings, channels: &[Channel], temperatures: &[Temperature]) {
    let assignments = ASSIGNMENTS.lock().unwrap();
    assignments.apply(readings, channels, temperatures);
    if *TUF_HEADERS {
        assignments.infer_tuf(readings, channels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "/lpc/nct6798d/0/fan/1";
    const B: &str = "/lpc/nct6798d/0/fan/2";

    fn channel(id: &str, label: &str, rpm: f32) -> Channel {
        Channel {
            id: id.into(),
            source: Source::Board,
            label: label.into(),
            rpm,
        }
    }

    #[test]
    fn tuf_mapping_is_limited_to_matching_board_and_controller_headers() {
        assert!(uses_tuf_headers(
            "ASUSTeK COMPUTER INC.",
            "TUF GAMING B550M-PLUS (WI-FI)"
        ));
        assert!(!uses_tuf_headers("Other", "TUF GAMING B550M-PLUS (WI-FI)"));
        assert!(!uses_tuf_headers("ASUS", "TUF GAMING B550M-PLUS II"));
        let mut readings = Readings::default();
        let map = Assignments::default();
        map.infer_tuf(
            &mut readings,
            &[
                channel("/lpc/nct6796d/0/fan/1", "fan #2", 1400.),
                channel(CPU_HEADER, "fan #3", 1800.),
                channel(SYS_HEADER, "fan #1", 1600.),
            ],
        );
        assert_eq!(readings.cpu_fan, None);
        assert_eq!(readings.system_fan, Some(1600.));
        map.infer_tuf(&mut readings, &[channel(CPU_HEADER, "fan #2", 850.)]);
        let mut sample = Readings::default();
        sample.supplement(readings);
        assert_eq!(sample.cpu_fan, Some(850.));
        assert_eq!(sample.system_fan, Some(1600.));
    }

    #[test]
    fn tuf_inference_preserves_named_and_manual_readings_and_zero_rpm() {
        let mut map = Assignments::default();
        let channels = [
            channel(CPU_HEADER, "fan #2", 0.),
            channel(SYS_HEADER, "fan #1", 900.),
            channel("/another/fan/0", "cpu fan", 1100.),
        ];
        let resolve = |map: &Assignments, fans: &[Channel]| {
            let mut r = Readings::default();
            map.apply(&mut r, fans, &[]);
            map.infer_tuf(&mut r, fans);
            r
        };
        assert_eq!(resolve(&map, &channels[..2]).cpu_fan, Some(0.));
        let named = resolve(&map, &channels);
        assert_eq!(named.cpu_fan, Some(1100.));
        map.set(SYS_HEADER, Some(Role::Cpu));
        let manual = resolve(&map, &channels);
        assert_eq!((manual.cpu_fan, manual.system_fan), (Some(900.), None));
        assert_eq!(resolve(&map, &channels[..1]).cpu_fan, None);
    }

    #[test]
    fn settings_toggle_a_single_role_and_reset_missing_channels() {
        let mut map = Assignments::default();
        assert!(map.automatic());
        map.choose(Some((A, Role::Cpu)));
        map.choose(Some((B, Role::Case)));
        assert!(!map.automatic());
        map.choose(Some((A, Role::Cpu)));
        assert_eq!(map.role(A), None);
        assert_eq!(map.role(B), Some(Role::Case));
        map.choose(Some((B, Role::Cpu)));
        assert_eq!(map.role(B), Some(Role::Cpu));
        assert_eq!(map.case, None);
        map.choose(None);
        assert!(Assignments::decode(&map.encode()).automatic());
    }

    #[test]
    fn assignments_round_trip_move_replace_and_clear() {
        let mut map = Assignments::default();
        map.set(A, Some(Role::Cpu));
        map.set(B, Some(Role::Case));
        assert_eq!(Assignments::decode(&map.encode()), map);
        map.set(B, Some(Role::Cpu));
        assert_eq!(map.role(A), None);
        assert_eq!(map.role(B), Some(Role::Cpu));
        assert_eq!(map.case, None);
        map.set(B, None);
        assert_eq!(Assignments::decode(&map.encode()), Assignments::default());
    }

    #[test]
    fn maps_by_id_accepts_stopped_fans_and_drops_stale_values() {
        let mut map = Assignments::default();
        let mut readings = Readings::default();
        map.set(A, Some(Role::Cpu));
        map.set(B, Some(Role::Case));
        map.apply(
            &mut readings,
            &[channel(B, "fan #2", 0.), channel(A, "fan #1", 1234.)],
            &[],
        );
        assert_eq!(readings.cpu_fan, Some(1234.));
        assert_eq!(readings.system_fan, Some(0.));
        map.apply(&mut readings, &[], &[]);
        assert_eq!(readings.cpu_fan, None);
        assert_eq!(readings.system_fan, None);
        map.set(B, None);
        readings.system_fan = Some(512.);
        for value in [f32::NAN, f32::INFINITY, -1., 65535.] {
            map.apply(&mut readings, &[channel(A, "fan #1", value)], &[]);
            assert_eq!(readings.cpu_fan, None);
            assert_eq!(readings.system_fan, Some(512.));
        }
    }

    #[test]
    fn manual_assignment_excludes_a_channel_from_the_other_automatic_role() {
        let mut map = Assignments::default();
        let channels = [channel(A, "cpu fan", 1320.), channel(B, "cpu fan #2", 0.)];
        let sample = |map: &Assignments, channels: &[Channel]| {
            let mut readings = Readings::default();
            map.apply(&mut readings, channels, &[]);
            (readings.cpu_fan, readings.system_fan)
        };
        assert_eq!(sample(&map, &channels), (Some(1320.), None));
        map.set(A, Some(Role::Case));
        assert_eq!(sample(&map, &channels[..1]), (None, Some(1320.)));
        assert_eq!(sample(&map, &channels), (Some(0.), Some(1320.)));
        map.set(A, None);
        assert_eq!(sample(&map, &channels), (Some(1320.), None));
        map.set(B, Some(Role::Cpu));
        assert_eq!(
            sample(&map, &[channel(B, "system fan", 0.)]),
            (Some(0.), None)
        );
    }
}
