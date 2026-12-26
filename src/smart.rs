//! Local activity recognition and independent strip profiles. No window titles,
//! command lines or activity history are needed to select a scene.
use crate::tr;
mod activity;
mod apps;
#[cfg(test)]
mod tests;
pub(crate) use activity::Activity;

use crate::modules::{Layout, Metric::*, Module, Style};
use crate::stats::Sample;
use std::{collections::BTreeMap, fmt::Write};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    #[default]
    Office,
    Game,
    Develop,
    Create,
    Transfer,
    Idle,
}

pub const SCENES: [Scene; 6] = [
    Scene::Office,
    Scene::Game,
    Scene::Develop,
    Scene::Create,
    Scene::Transfer,
    Scene::Idle,
];

impl Scene {
    fn key(self) -> &'static str {
        ["office", "game", "develop", "create", "transfer", "idle"][self as usize]
    }

    pub fn label(self) -> &'static str {
        [
            tr("日常办公", "Office"),
            tr("游戏", "Gaming"),
            tr("开发", "Coding"),
            tr("创作", "Creative"),
            tr("下载", "Download"),
            tr("空闲", "Idle"),
        ][self as usize]
    }

    fn parse(key: &str) -> Option<Self> {
        SCENES.into_iter().find(|s| s.key() == key)
    }

    fn preset(self) -> Layout {
        let metrics: &[_] = match self {
            Self::Office => &[Cpu, Ram, Down, Up],
            Self::Game if cfg!(windows) => &[Fps, Frame, Gpu, Vram, GpuTemp, CpuTemp],
            Self::Game => &[Gpu, Vram, GpuTemp, Cpu, CpuTemp],
            Self::Develop => &[Cpu, Ram, CpuTemp, Read, Write],
            Self::Create => &[Cpu, Gpu, Ram, Vram, GpuPower, GpuTemp],
            Self::Transfer => &[Down, Up, Write, Read],
            Self::Idle => &[Cpu, Ram],
        };
        Layout {
            split: false,
            items: metrics
                .iter()
                .map(|&metric| Module {
                    metric,
                    style: match metric {
                        Cpu | Ram | Gpu => Style::Ring,
                        Frame | Down if matches!(self, Self::Game | Self::Transfer) => Style::Trend,
                        _ => Style::Number,
                    },
                })
                .collect(),
        }
    }
}

pub struct Smart {
    pub enabled: bool,
    pub layouts: [Layout; SCENES.len()],
    pub rules: BTreeMap<String, Scene>,
    pub active: Scene,
    pending: Option<(Scene, u64)>,
    last_sample: Option<u64>,
}

impl Smart {
    pub fn read(data: &str) -> Self {
        let mut smart = Self {
            enabled: false,
            layouts: SCENES.map(Scene::preset),
            rules: BTreeMap::new(),
            active: Scene::Office,
            pending: None,
            last_sample: None,
        };
        for line in data.lines().skip(1) {
            if let Some(value) = line.strip_prefix("smart=") {
                smart.enabled = value == "1";
            } else if let Some((key, value)) =
                line.strip_prefix("scene.").and_then(|s| s.split_once('='))
                && let Some(scene) = Scene::parse(key)
                && let Some(layout) = Layout::decode(value)
            {
                smart.layouts[scene as usize] = layout;
            } else if let Some((app, key)) =
                line.strip_prefix("app.").and_then(|s| s.rsplit_once('='))
                && let Some(scene) = Scene::parse(key)
            {
                smart.bind(app, Some(scene));
            }
        }
        smart
    }

    pub fn append_config(&self, out: &mut String) {
        // Retain the two-line format until the user opts in or edits a preset.
        if !self.enabled && self.rules.is_empty() && self.layouts == SCENES.map(Scene::preset) {
            return;
        }
        let _ = write!(out, "\nsmart={}", u8::from(self.enabled));
        for scene in SCENES {
            let _ = write!(
                out,
                "\nscene.{}={}",
                scene.key(),
                self.layouts[scene as usize].encode()
            );
        }
        for (app, scene) in &self.rules {
            let _ = write!(out, "\napp.{app}={}", scene.key());
        }
    }

    fn bind(&mut self, app: &str, scene: Option<Scene>) {
        if app.is_empty() || app.contains(['/', '\\', '|']) || app.chars().any(char::is_control) {
            return;
        }
        let key = app.to_lowercase();
        if let Some(scene) = scene {
            self.rules.insert(key, scene);
        } else {
            self.rules.remove(&key);
        }
        self.pending = None;
    }

    pub fn set_rule(&mut self, app: &str, scene: Option<Scene>, data: &Sample) {
        let key = app.to_lowercase();
        if self.rules.get(&key).copied() == scene {
            return;
        }
        self.bind(app, scene);
        // Explicit user choices take effect immediately. Removing a rule from
        // the management list must not switch an unrelated foreground app.
        if self.enabled
            && let Some(activity) = &data.activity
            && activity.app.to_lowercase() == key
        {
            self.active = scene.unwrap_or_else(|| classify(&key, activity, data, Scene::Office));
        }
    }

    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
        self.active = Scene::Office;
        self.clear_pending();
    }

    pub fn clear_pending(&mut self) {
        self.pending = None;
        self.last_sample = None;
    }

    // Only fresh counter samples vote. Rendering more frames must never shorten
    // the dwell time, and time hidden or suspended cannot confirm a candidate.
    pub fn observe(&mut self, data: &Sample, now: u64) {
        let Some(activity) = data
            .activity
            .as_ref()
            .filter(|a| self.enabled && !a.own_window)
        else {
            self.clear_pending();
            return;
        };
        if self
            .last_sample
            .replace(now)
            .is_none_or(|t| now.saturating_sub(t) > 2600)
        {
            self.pending = None;
        }
        let app = activity.app.to_lowercase();
        let forced = self.rules.get(&app).copied();
        let next = forced.unwrap_or_else(|| classify(&app, activity, data, self.active));
        if next == self.active {
            self.pending = None;
            return;
        }
        let delay = match (self.active, next) {
            _ if forced.is_some() => 800,
            (Scene::Idle, _) if activity.idle_ms.is_none_or(|ms| ms < 180_000) => 0,
            (Scene::Game, _) => 5500,
            (_, Scene::Transfer) => 3800,
            (Scene::Idle, _) => 1750,
            (_, Scene::Idle) => 0,
            (Scene::Transfer, _) => 2800,
            (_, Scene::Game) => 950,
            _ => 1750,
        };
        let since = match self.pending {
            Some((scene, start)) if scene == next => start,
            _ => now,
        };
        if now.saturating_sub(since) >= delay {
            self.active = next;
            self.pending = None;
        } else {
            self.pending = Some((next, since));
        }
    }
}

fn classify(app: &str, activity: &Activity, data: &Sample, active: Scene) -> Scene {
    use apps::AppKind;
    let kind = AppKind::identify(app);
    let gpu = data.gpu_load.unwrap_or_default();
    let cpu = data.cpu.unwrap_or_default();
    let fps = data.fps.unwrap_or_default();
    let down = data.net[0].unwrap_or_default() / 1048576.;
    let write = data.disk[1].unwrap_or_default() / 1048576.;

    // Browsers, players and editors can also generate Present events.
    // Require independent evidence of rendering for unfamiliar applications.
    let rendering = if active == Scene::Game {
        (fps >= 20. && (activity.fullscreen || gpu >= 20.)) || (activity.fullscreen && gpu >= 35.)
    } else {
        (activity.fullscreen && ((fps >= 24. && gpu >= 18.) || fps >= 80. || gpu >= 60.))
            || (fps >= 45. && gpu >= 45.)
    };
    if kind == AppKind::Game || (kind == AppKind::Other && (activity.game_path || rendering)) {
        return Scene::Game;
    }

    // Use separate entry and exit thresholds. A slow download in a dedicated
    // client should not drop back into Office after passing its entry test.
    let transfer = down >= 5.
        || (down >= 2. && write >= 0.5)
        || (kind == AppKind::Downloader && down >= 0.5)
        || (active == Scene::Transfer && down >= 0.75);
    let watching = kind == AppKind::Player || (kind == AppKind::Browser && activity.fullscreen);
    if transfer && !watching && !matches!(kind, AppKind::Studio | AppKind::Editor) {
        return Scene::Transfer;
    }

    let quiet = if active == Scene::Idle {
        cpu < 35. && gpu < 35. && down < 1.5 && write < 4. && fps < 25.
    } else {
        cpu < 25. && gpu < 25. && down < 0.75 && write < 2. && fps < 20.
    };
    if quiet
        && !watching
        && !activity.fullscreen
        && activity.idle_ms.is_some_and(|ms| ms >= 180_000)
    {
        return Scene::Idle;
    }
    match kind {
        AppKind::Studio => Scene::Create,
        AppKind::Editor => Scene::Develop,
        _ => Scene::Office,
    }
}
