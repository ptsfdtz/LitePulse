//! Schedule release checks and persist notification preferences.
mod release;

use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    thread::{self, JoinHandle},
    time::SystemTime,
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 24 * 60 * 60;
const RETRY: u64 = 60 * 60;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Cache {
    disabled: bool,
    checked_at: u64,
    failed: bool,
    available: Option<String>,
    notified: Option<String>,
}

impl Cache {
    fn due(&self, now: u64) -> bool {
        let interval = if self.failed { RETRY } else { DAY };
        !self.disabled
            && (self.checked_at == 0 || self.checked_at > now || now - self.checked_at >= interval)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Idle,
    Refresh,
    Notify,
}

#[derive(Default)]
pub struct Updates {
    // No path in the GUI self-test, which also disables network requests.
    path: Option<PathBuf>,
    cache: Cache,
    pending: Option<JoinHandle<Option<String>>>,
    manual: bool,
    pub save_failed: bool,
}

impl Updates {
    pub fn load(path: PathBuf) -> Self {
        let mut cache: Cache = fs::read(&path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        // Never trust a cached tag as a URL, or offer a version now installed.
        cache.available = cache.available.filter(|tag| release::newer(tag, CURRENT));
        Self {
            path: Some(path),
            cache,
            ..Self::default()
        }
    }

    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let write = || -> io::Result<()> {
            let tmp = path.with_extension("json.tmp");
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&tmp, serde_json::to_vec(&self.cache)?)?;
            fs::rename(tmp, path)
        };
        self.save_failed = write().is_err();
    }

    pub fn enabled(&self) -> bool {
        !self.cache.disabled
    }

    pub fn toggle(&mut self) {
        self.cache.disabled = !self.cache.disabled;
        self.save();
    }

    pub fn available(&self) -> Option<&str> {
        self.cache.available.as_deref()
    }

    pub fn release_url(&self) -> Option<String> {
        self.available().map(release::url)
    }

    pub fn checking(&self) -> bool {
        self.pending.is_some()
    }

    pub fn checking_manually(&self) -> bool {
        self.manual && self.checking()
    }

    pub fn failed(&self) -> bool {
        self.cache.failed
    }

    pub fn checked(&self) -> bool {
        self.cache.checked_at != 0
    }

    // Called by the existing UI loop, including while the strip is hidden.
    // No timer thread or HTTP client is kept alive between checks.
    pub fn poll(&mut self, manual: bool) -> Change {
        if self.path.is_none() {
            return Change::Idle;
        }
        let now = SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_secs();
        if let Some(task) = &self.pending {
            self.manual |= manual;
            if !task.is_finished() {
                return Change::Idle;
            }
            let result = self.pending.take().unwrap().join().ok().flatten();
            return self.finish(result, now);
        }
        if !manual && !self.cache.due(now) {
            return Change::Idle;
        }
        self.manual = manual;
        match thread::Builder::new()
            .name("release-check".into())
            .spawn(|| release::fetch().ok())
        {
            Ok(task) => {
                self.pending = Some(task);
                Change::Refresh
            }
            Err(_) => self.finish(None, now),
        }
    }

    fn finish(&mut self, tag: Option<String>, now: u64) -> Change {
        if !self.manual && !self.enabled() {
            // The user turned off automatic checks while the request was in flight.
            return Change::Refresh;
        }
        self.cache.checked_at = now;
        self.cache.failed = tag.is_none();
        let mut change = Change::Refresh;
        if let Some(tag) = tag {
            self.cache.available = release::newer(&tag, CURRENT).then_some(tag);
            if let Some(tag) = self.available() {
                let version = tag.trim_start_matches('v');
                if self.cache.notified.as_deref() != Some(version) {
                    if !self.manual {
                        change = Change::Notify;
                    }
                    self.cache.notified = Some(version.to_owned());
                }
            }
        }
        self.save();
        change
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_success_failure_and_clock_rollback() {
        let mut cache = Cache::default();
        assert!(cache.due(1));
        cache.checked_at = 500;
        assert!(!cache.due(500 + DAY - 1));
        assert!(cache.due(500 + DAY));
        assert!(cache.due(499));
        cache.failed = true;
        assert!(!cache.due(500 + RETRY - 1));
        assert!(cache.due(500 + RETRY));
        cache.disabled = true;
        assert!(!cache.due(499));
        assert!(!cache.due(500 + DAY));
    }

    #[test]
    fn notification_and_preferences_survive_restarts_and_transient_failures() {
        let path = std::env::temp_dir().join(format!("lp-updates-{}.json", std::process::id()));
        let mut updates = Updates::load(path.clone());
        assert!(updates.enabled());
        assert_eq!(updates.finish(Some("v99.1.0".into()), 10), Change::Notify);
        assert!(!updates.save_failed);
        let mut updates = Updates::load(path.clone());
        assert_eq!(updates.finish(None, 20), Change::Refresh);
        assert!(updates.failed());
        assert_eq!(
            updates.release_url().unwrap(),
            "https://github.com/ptsfdtz/LitePulse/releases/tag/v99.1.0"
        );
        assert_eq!(updates.finish(Some("99.1.0".into()), 30), Change::Refresh);
        assert!(!updates.failed());
        assert_eq!(updates.finish(Some("99.2.0".into()), 40), Change::Notify);
        updates.toggle();
        let mut updates = Updates::load(path.clone());
        assert!(!updates.enabled());
        assert_eq!(updates.poll(false), Change::Idle);
        assert_eq!(updates.finish(Some("v99.3.0".into()), 50), Change::Refresh);
        assert_eq!(updates.available(), Some("99.2.0"));
        updates.manual = true;
        assert_eq!(updates.finish(Some("v99.3.0".into()), 60), Change::Refresh);
        assert_eq!(updates.available(), Some("v99.3.0"));
        assert!(!updates.enabled());
        updates.toggle();
        assert_eq!(updates.finish(Some("v1.0.0".into()), 70), Change::Refresh);
        assert_eq!(updates.available(), None);
        assert!(updates.checked());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn cached_tags_cannot_redirect_the_browser_or_offer_installed_versions() {
        let path = std::env::temp_dir().join(format!("lp-tags-{}.json", std::process::id()));
        for tag in [
            CURRENT,
            "v0.1.0",
            "https://example.com",
            "../other",
            "v4.0.0-rc",
        ] {
            fs::write(&path, serde_json::json!({"available":tag}).to_string()).unwrap();
            assert!(Updates::load(path.clone()).release_url().is_none());
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_manual_check_waits_for_an_existing_request_until_its_result_is_ready() {
        let path = std::env::temp_dir().join(format!("lp-manual-{}.json", std::process::id()));
        let (send, receive) = std::sync::mpsc::channel();
        let mut updates = Updates {
            path: Some(path.clone()),
            pending: Some(thread::spawn(move || receive.recv().ok())),
            ..Updates::default()
        };
        assert!(!updates.checking_manually());
        assert_eq!(updates.poll(true), Change::Idle);
        assert!(updates.checking_manually());
        assert_eq!(updates.poll(false), Change::Idle);
        assert!(updates.checking_manually());

        send.send("v99.0.0".into()).unwrap();
        while !updates.pending.as_ref().unwrap().is_finished() {
            thread::yield_now();
        }
        assert_eq!(updates.poll(false), Change::Refresh);
        assert!(!updates.checking_manually());
        assert_eq!(updates.available(), Some("v99.0.0"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn self_test_never_sends_even_a_manual_request() {
        let mut updates = Updates::default();
        for manual in [false, true] {
            assert_eq!(updates.poll(manual), Change::Idle);
            assert!(!updates.checking());
        }
    }
}
