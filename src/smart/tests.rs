use super::*;
use Scene::*;

fn sample(app: &str) -> Sample {
    Sample {
        activity: Some(Activity {
            app: app.to_owned(),
            ..Default::default()
        }),
        cpu: Some(6.),
        gpu_load: Some(10.),
        net: [Some(0.), Some(0.)],
        disk: [Some(0.), Some(0.)],
        ..Default::default()
    }
}

fn result(data: &Sample, active: Scene) -> Scene {
    let a = data.activity.as_ref().unwrap();
    classify(&a.app.to_lowercase(), a, data, active)
}

#[test]
fn real_world_apps_and_frames_do_not_imply_a_game() {
    for (app, scene) in [
        ("Chrome.exe", Office),
        ("msedge.exe", Office),
        ("vlc.exe", Office),
        ("PotPlayerMini64.exe", Office),
        ("POWERPNT.EXE", Office),
        ("Steam.exe", Office),
        ("Code.exe", Develop),
        ("Xcode", Develop),
        ("idea64.exe", Develop),
        ("blender.exe", Create),
        ("JianYingPro.exe", Create),
        ("UnrealEditor.exe", Create),
        ("Adobe Premiere Pro.exe", Create),
        ("cs2.exe", Game),
        ("DOTA2", Game),
        ("Example-Win64-Shipping.exe", Game),
    ] {
        let mut data = sample(app);
        assert_eq!(result(&data, Office), scene, "{app}");
        data.activity.as_mut().unwrap().fullscreen = true;
        data.fps = Some(144.);
        data.gpu_load = Some(96.);
        assert_eq!(result(&data, Game), scene, "{app}");
        assert_eq!(result(&data, Office), scene, "{app}");
    }
}

#[test]
fn recognizes_unlisted_games_and_tolerates_a_lower_rate_once_in_game() {
    let mut data = sample("example.exe");
    data.activity.as_mut().unwrap().fullscreen = true;
    assert_eq!(result(&data, Office), Office);
    data.gpu_load = Some(80.);
    assert_eq!(result(&data, Office), Game);
    data.activity.as_mut().unwrap().fullscreen = false;
    assert_eq!(result(&data, Office), Office);
    data.fps = Some(70.);
    assert_eq!(result(&data, Office), Game);
    data.fps = Some(25.);
    assert_eq!(result(&data, Game), Game);
    assert_eq!(result(&data, Office), Office);
}

#[test]
fn slow_download_and_idle_thresholds_cannot_oscillate_on_steady_input() {
    let mut data = sample("qBittorrent.exe");
    data.net[0] = Some(0.6 * 1048576.);
    assert_eq!(result(&data, Office), Transfer);
    assert_eq!(result(&data, Transfer), Transfer);
    data.activity = Some(Activity {
        app: "chrome.exe".into(),
        fullscreen: true,
        ..Default::default()
    });
    data.net[0] = Some(15. * 1048576.);
    assert_eq!(result(&data, Office), Office);

    let mut idle = sample("explorer.exe");
    idle.activity.as_mut().unwrap().idle_ms = Some(190000);
    idle.cpu = Some(27.);
    assert_eq!(result(&idle, Office), Office);
    assert_eq!(result(&idle, Idle), Idle);
    idle.activity.as_mut().unwrap().idle_ms = Some(1);
    assert_eq!(result(&idle, Idle), Office);
}

#[test]
fn focusing_litepulse_never_changes_the_recognized_scene() {
    let mut smart = Smart::read("\nsmart=1");
    smart.active = Game;
    let mut data = sample("LitePulse.exe");
    data.activity.as_mut().unwrap().own_window = true;
    for now in (0..10_000).step_by(1000) {
        smart.observe(&data, now);
    }
    assert_eq!(smart.active, Game);
}

#[test]
fn sustained_network_use_beats_idle_but_not_an_active_game() {
    let mut smart = Smart::read("\nsmart=1");
    let mut download = sample("msedge.exe");
    download.net[0] = Some(3. * 1048576.);
    download.disk[1] = Some(4. * 1048576.);
    download.activity.as_mut().unwrap().idle_ms = Some(720_000);
    for i in 0..4 {
        smart.observe(&download, 1000 * i);
        assert_eq!(smart.active, Office);
    }
    smart.observe(&download, 4000);
    assert_eq!(smart.active, Transfer);
    download.net[0] = Some(1048576.);
    assert_eq!(result(&download, Transfer), Transfer);
    download.activity.as_mut().unwrap().app = "cs2.exe".into();
    assert_eq!(result(&download, Transfer), Game);
    let mut idle = sample("explorer.exe");
    idle.activity.as_mut().unwrap().idle_ms = Some(180_000);
    smart.observe(&idle, 5000);
    assert_eq!(smart.active, Idle);
    smart.observe(&sample("Code.exe"), 6000);
    assert_eq!(smart.active, Develop);
}

#[test]
fn short_alt_tab_or_missing_fps_does_not_flip_the_strip() {
    let mut smart = Smart::read("\nsmart=1");
    let game = sample("GenshinImpact.exe");
    let office = sample("chrome.exe");
    smart.observe(&game, 0);
    assert_eq!(smart.active, Office);
    smart.observe(&game, 1000);
    assert_eq!(smart.active, Game);
    for i in 2..=7 {
        smart.observe(&office, i * 1000);
        assert_eq!(smart.active, Game);
    }
    smart.observe(&game, 8000);
    for i in 9..=14 {
        smart.observe(&office, i * 1000);
        assert_eq!(smart.active, Game);
    }
    smart.observe(&office, 15000);
    assert_eq!(smart.active, Office);
}

#[test]
fn switching_requires_consecutive_fresh_samples_and_respects_disabled_mode() {
    let mut smart = Smart::read("");
    for i in 0..5 {
        smart.observe(&sample("blender.exe"), i * 1000);
    }
    assert_eq!(smart.active, Office);
    smart.toggle();
    smart.observe(&sample("blender.exe"), 5000);
    smart.observe(&sample("blender.exe"), 45000);
    assert_eq!(smart.active, Office);
    smart.observe(&Sample::default(), 46000);
    smart.observe(&sample("blender.exe"), 47000);
    smart.observe(&sample("blender.exe"), 48000);
    assert_eq!(smart.active, Office);
    smart.observe(&sample("blender.exe"), 49000);
    assert_eq!(smart.active, Create);
    smart.toggle();
    assert_eq!(smart.active, Office);
}

#[test]
fn user_rules_override_detection_and_remove_independently() {
    let mut smart = Smart::read("\nsmart=1");
    smart.bind("Code.exe", Some(Game));
    smart.bind("other.exe", Some(Create));
    for i in 0..3 {
        smart.observe(&sample("CODE.EXE"), 1000 * i);
    }
    assert_eq!(smart.active, Game);
    smart.bind("code.exe", None);
    for i in 3..=9 {
        smart.observe(&sample("Code.exe"), 1000 * i);
    }
    assert_eq!(smart.active, Develop);
    assert_eq!(smart.rules.get("other.exe"), Some(&Create));
}

#[test]
fn manually_changing_or_releasing_a_rule_applies_to_the_current_app_only() {
    let mut smart = Smart::read("\nsmart=1");
    let app = sample("Code.exe");
    smart.set_rule("code.exe", Some(Game), &app);
    assert_eq!(smart.active, Game);
    smart.set_rule("other.exe", Some(Create), &app);
    assert_eq!(smart.active, Game);
    smart.set_rule("code.exe", None, &app);
    assert_eq!(smart.active, Develop);
}

#[test]
fn invalid_profiles_fall_back_individually_and_rules_cannot_inject_lines() {
    let mut smart = Smart::read(
        "flags\nsmart=1\nscene.game=garbage\nscene.office=1|up:1\nscene.unknown=1|cpu:0\napp.Test.exe=game",
    );
    assert_eq!(smart.layouts[Game as usize], Game.preset());
    assert_eq!(smart.layouts[Office as usize].encode(), "1|up:1");
    smart.bind("a\nsmart=0", Some(Office));
    smart.bind("c:\\example.exe", Some(Develop));
    smart.bind("名字=x.exe", Some(Idle));
    let mut out = "flags".to_owned();
    smart.append_config(&mut out);
    let saved = Smart::read(&out);
    assert!(saved.enabled);
    assert_eq!(saved.rules.len(), 2);
    assert_eq!(saved.rules.get("test.exe"), Some(&Game));
    assert_eq!(saved.rules.get("名字=x.exe"), Some(&Idle));
    assert_eq!(saved.layouts, smart.layouts);
}
