fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=meter.ico");
        println!("cargo:rerun-if-changed=app.rc");
        println!("cargo:rerun-if-changed=app.manifest");
        let version = [
            format!(
                "LP_VERSION={},{},{},0",
                env!("CARGO_PKG_VERSION_MAJOR"),
                env!("CARGO_PKG_VERSION_MINOR"),
                env!("CARGO_PKG_VERSION_PATCH")
            ),
            format!(r#"LP_VERSION_STRING="{}""#, env!("CARGO_PKG_VERSION")),
        ];
        embed_resource::compile("app.rc", version)
            .manifest_required()
            .unwrap();
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
            build_sensors();
        }
    }
}

#[cfg(windows)]
fn build_sensors() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=windows-sensors");
    println!("cargo:rerun-if-env-changed=LITEPULSE_SENSOR_CACHE");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let system = PathBuf::from(env::var_os("SystemRoot").unwrap());
    let restore = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .env_remove("PSModulePath")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "RemoteSigned",
        ])
        .args(["-File", "windows-sensors/prepare.ps1", "-Destination"])
        .arg(&out)
        .status()
        .expect("start Windows PowerShell to restore sensor dependencies");
    assert!(
        restore.success(),
        "could not prepare Windows sensor libraries"
    );

    let mut csc = Command::new(system.join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe"));
    csc.current_dir(&out)
        .args([
            "/nologo",
            "/utf8output",
            "/platform:x64",
            "/target:exe",
            "/optimize+",
        ])
        .args([
            "/out:LitePulse.Sensors.exe",
            "/reference:System.Management.dll",
            "/reference:LibreHardwareMonitorLib.dll",
        ]);
    let lock = std::fs::read_to_string("windows-sensors/packages.lock").unwrap();
    for line in lock.lines().skip(1) {
        let (name, _) = line.split_once(',').expect("invalid sensor package");
        csc.arg(format!("/resource:{name}.dll,{name}.dll"));
    }
    let sources = env::current_dir().unwrap().join("windows-sensors");
    let output = csc
        .arg(sources.join("Probe.cs"))
        .arg(sources.join("Providers.cs"))
        .arg(sources.join("Legion.cs"))
        .arg(sources.join("IntelZones.cs"))
        .arg(sources.join("Oem.cs"))
        .output()
        .expect("run .NET Framework csc");
    assert!(
        output.status.success(),
        "could not compile LitePulse.Sensors\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
