//! Fallback for drivers with per-client counters but no gpu_busy_percent.
//! https://docs.kernel.org/gpu/drm-usage-stats.html
use super::{Path, PathBuf, fs, paths};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Engine {
    ns: Option<u64>,     // i915, amdgpu
    cycles: Option<u64>, // xe
    total: Option<u64>,
    capacity: u64,
}

type Clients = HashMap<u64, HashMap<String, Engine>>;

fn record(snapshot: &mut Clients, slot: &str, info: &str) {
    let mut id = None;
    let mut same_card = false;
    let fields = info.lines().filter_map(|line| line.split_once(':'));
    for (key, value) in fields.clone() {
        match key {
            "drm-pdev" => same_card = value.trim() == slot,
            "drm-client-id" => id = value.trim().parse().ok(),
            _ => {}
        }
    }
    let Some(id) = id else { return };
    // Duplicated descriptors and descriptors inherited after fork refer to
    // the same client and must contribute only once.
    if !same_card || snapshot.contains_key(&id) {
        return;
    }
    let engines = snapshot.entry(id).or_default();
    for (key, value) in fields {
        let mut value = value.split_ascii_whitespace();
        let Some(n) = value.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        if let Some(engine) = key.strip_prefix("drm-engine-capacity-") {
            engines.entry(engine.into()).or_default().capacity = n;
        } else if let Some(engine) = key.strip_prefix("drm-engine-")
            && value.next() == Some("ns")
        {
            engines.entry(engine.into()).or_default().ns = Some(n);
        } else if let Some(engine) = key.strip_prefix("drm-cycles-") {
            engines.entry(engine.into()).or_default().cycles = Some(n);
        } else if let Some(engine) = key.strip_prefix("drm-total-cycles-") {
            engines.entry(engine.into()).or_default().total = Some(n);
        }
    }
}

fn load(previous: &Clients, current: &mut Clients, elapsed: Duration) -> Option<f32> {
    let mut rates = HashMap::<&str, f64>::new();
    for (id, engines) in current {
        let Some(old) = previous.get(id) else {
            continue;
        };
        for (name, engine) in engines {
            let Some(base) = old.get(name) else { continue };
            let (busy, last, interval) = match (&mut engine.ns, base.ns) {
                (Some(n), Some(before)) => (n, before, elapsed.as_nanos() as u64),
                _ => match (&mut engine.cycles, base.cycles, engine.total, base.total) {
                    (Some(n), Some(before), Some(t), Some(t0)) => (n, before, t.saturating_sub(t0)),
                    _ => continue,
                },
            };
            if interval == 0 {
                continue;
            }
            // A driver may temporarily report less busy time than before.
            *busy = (*busy).max(last);
            *rates.entry(name).or_default() +=
                (*busy - last) as f64 / interval as f64 / engine.capacity.max(1) as f64;
        }
    }
    rates
        .into_values()
        .reduce(f64::max)
        .map(|v| (v * 100.).min(100.) as f32)
}

fn discover(device: &Path) -> Vec<PathBuf> {
    // Even querying fdinfo may wake a suspended adapter. Only open fdinfo
    // for the selected card and its render node.
    let nodes = paths(device.join("drm"))
        .filter_map(|node| Some(Path::new("/dev/dri").join(node.file_name()?)))
        .collect::<Vec<_>>();
    let mut files = Vec::new();
    if nodes.is_empty() {
        return files;
    }
    for process in paths("/proc") {
        if !process
            .file_name()
            .is_some_and(|pid| pid.as_encoded_bytes().iter().all(u8::is_ascii_digit))
        {
            continue;
        }
        for fd in paths(process.join("fd")) {
            if let Ok(dev) = fs::read_link(&fd)
                && nodes.contains(&dev)
                && let Some(number) = fd.file_name()
            {
                files.push(process.join("fdinfo").join(number));
            }
        }
    }
    files
}

#[derive(Default)]
pub(super) struct Tracker {
    files: Vec<PathBuf>,
    discovered: Option<Instant>,
    previous: Clients,
    time: Option<Instant>,
}

impl Tracker {
    pub(super) fn sample(&mut self, device: &Path, slot: &str) -> Option<f32> {
        // Only enumerate descriptors occasionally. Between scans read just
        // known DRM clients, subject to the current user's procfs permissions.
        if self
            .discovered
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.files = discover(device);
            self.discovered = Some(Instant::now());
        }
        let mut current = Clients::new();
        for file in &self.files {
            if let Ok(info) = fs::read_to_string(file) {
                record(&mut current, slot, &info);
            }
        }
        let now = Instant::now();
        let previous = std::mem::replace(&mut self.previous, current);
        let elapsed = now - self.time.replace(now)?;
        if elapsed > Duration::from_secs(5) {
            return None;
        }
        load(&previous, &mut self.previous, elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(lines: &str) -> Clients {
        let mut clients = Clients::new();
        for client in lines.split(';') {
            record(
                &mut clients,
                "0000:00:02.0",
                &format!("drm-pdev: 0000:00:02.0\ndrm-client-id: {client}"),
            );
        }
        clients
    }

    #[test]
    fn i915_combines_distinct_clients_and_handles_counter_regressions() {
        let old = snapshot("1\ndrm-engine-render: 10 ns;2\ndrm-engine-render: 20 ns");
        let mut now = snapshot(
            "1\ndrm-engine-render: 40 ns;1\ndrm-engine-render: 40 ns;2\ndrm-engine-render: 50 ns",
        );
        record(
            &mut now,
            "0000:00:02.0",
            "drm-pdev: 0000:01:00.0\ndrm-client-id: 3",
        );
        assert_eq!(now.len(), 2);
        assert_eq!(load(&old, &mut now, Duration::from_nanos(100)), Some(60.));
        let mut regressed = snapshot("2\ndrm-engine-render: 40 ns");
        assert_eq!(
            load(&now, &mut regressed, Duration::from_nanos(100)),
            Some(0.)
        );
        assert_eq!(regressed[&2]["render"].ns, Some(50));
    }

    #[test]
    fn xe_uses_cycle_deltas_and_engine_capacity() {
        let old = snapshot("4\ndrm-cycles-vcs: 10\ndrm-total-cycles-vcs: 100");
        let mut now = snapshot(
            "4\ndrm-cycles-vcs: 60\ndrm-total-cycles-vcs: 200\ndrm-engine-capacity-vcs: 2",
        );
        assert_eq!(load(&Clients::new(), &mut now, Duration::ZERO), None);
        assert_eq!(load(&old, &mut now, Duration::from_secs(1)), Some(25.));
    }
}
