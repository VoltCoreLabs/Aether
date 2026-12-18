use browser_domain::TabId;
#[cfg(feature = "native-ui")]
use std::path::PathBuf;
use std::process::Command;

#[cfg(all(test, not(feature = "native-ui")))]
mod retained_tab;
#[cfg(feature = "native-ui")]
mod window;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let local_split = match local_split_path(&args) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    if args.first().is_some_and(|arg| arg == "--engine-smoke") {
        if let Err(error) = engine_smoke() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let tab = TabId::new(1).expect("initial tab ID must be nonzero");
    #[cfg(feature = "native-ui")]
    {
        if let Some(host) = local_split {
            if let Err(error) = window::run_local_split(tab, &host) {
                eprintln!("Не удалось запустить локальное разделение Servo: {error}");
                std::process::exit(1);
            }
            return;
        }
        let preview = match aether::sidebar::PreviewSide::from_args(args.into_iter()) {
            Ok(preview) => preview,
            Err(_) => {
                eprintln!("Выберите либо --left-sidebar-preview, либо --right-sidebar-preview.");
                std::process::exit(1);
            }
        };
        match resolve_engine_host() {
            Ok(engine_host) => window::run(tab, engine_host, preview),
            Err(error) => {
                eprintln!("Не удалось подготовить Servo: {error}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(feature = "native-ui"))]
    {
        if local_split.is_some() {
            eprintln!("Локальное разделение требует сборку с native-ui.");
            std::process::exit(1);
        }
        println!(
            "Aether {} | domain smoke: TabId({})",
            env!("CARGO_PKG_VERSION"),
            tab.get()
        );
    }
}

fn local_split_path(
    args: &[std::ffi::OsString],
) -> Result<Option<std::path::PathBuf>, &'static str> {
    const FLAG: &str = "--local-split-preview";
    if !args.iter().any(|arg| arg == FLAG) {
        return Ok(None);
    }
    match args {
        [flag, host] if flag == FLAG && !host.is_empty() && host != FLAG => {
            Ok(Some(std::path::PathBuf::from(host)))
        }
        _ => Err("Используйте --local-split-preview <локальный host со split-v2>."),
    }
}

#[cfg(feature = "native-ui")]
fn resolve_engine_host() -> Result<window::EngineLaunch, String> {
    for variable in ["AETHER_ENGINE_HOST", "AETHER_WEBVIEW"] {
        if let Some(path) = std::env::var_os(variable) {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Ok(path.into());
            }
            return Err(format!(
                "исполняемый файл из {variable} не найден: {}",
                path.display()
            ));
        }
    }
    if let Some(sibling) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .map(|dir| {
            dir.join(format!(
                "aether-engine-host{}",
                std::env::consts::EXE_SUFFIX
            ))
        })
        && sibling.is_file()
    {
        #[cfg(windows)]
        check_windows_engine_bundle(&sibling)?;
        return Ok(window::EngineLaunch {
            executable: sibling,
            report_history: true,
        });
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let project_root = manifest_dir
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or("не удалось определить корень проекта")?;
    let target_dir = project_root.join("apps/engine-host/target");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    #[cfg(windows)]
    let mut build = windows_engine_host_build_command(project_root, profile == "release");
    #[cfg(not(windows))]
    let mut build = engine_host_build_command(
        &project_root.join("apps/engine-host/Cargo.toml"),
        profile == "release",
    );
    let status = build
        .env("CARGO_TARGET_DIR", &target_dir)
        .current_dir(project_root.join("apps/engine-host"))
        .status()
        .map_err(|error| format!("не удалось запустить Cargo для Servo: {error}"))?;
    if !status.success() {
        return Err(format!("сборка Servo завершилась с кодом {status}"));
    }
    let executable = format!("aether-engine-host{}", std::env::consts::EXE_SUFFIX);
    let path = target_dir.join(profile).join(executable);
    if !path.is_file() {
        return Err(format!("Cargo не создал {}", path.display()));
    }
    #[cfg(windows)]
    check_windows_engine_bundle(&path)?;
    Ok(window::EngineLaunch {
        executable: path,
        report_history: true,
    })
}

#[cfg(any(test, all(windows, feature = "native-ui")))]
fn check_windows_engine_bundle(executable: &std::path::Path) -> Result<(), String> {
    let directory = executable
        .parent()
        .ok_or("не удалось определить каталог Servo")?;
    for name in ["libEGL.dll", "libGLESv2.dll"] {
        let path = directory.join(name);
        if !std::fs::symlink_metadata(&path).is_ok_and(|info| info.is_file() && info.len() != 0) {
            return Err(format!(
                "Нет обязательного файла комплекта Servo: {}. Используйте сборку Windows с DLL рядом с исполняемым файлом.",
                path.display(),
            ));
        }
    }
    Ok(())
}

#[cfg(any(test, all(windows, feature = "native-ui")))]
fn windows_engine_host_build_command(project_root: &std::path::Path, release: bool) -> Command {
    let mut command = Command::new("pwsh");
    command
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
        .arg(project_root.join("scripts/dev/build-windows-engine.ps1"));
    if release {
        command.arg("-Release");
    }
    command
}

#[cfg(any(test, all(not(windows), feature = "native-ui")))]
fn engine_host_build_command(manifest: &std::path::Path, release: bool) -> Command {
    // Implicit builds stay on the production defaults, not opt-in host features.
    let mut command = Command::new("cargo");
    command
        .arg("build")
        .arg("--locked")
        .arg("--manifest-path")
        .arg(manifest);
    if release {
        command.arg("--release");
    }
    command
}

fn engine_smoke() -> Result<(), String> {
    let path = std::env::var_os("AETHER_ENGINE_HOST")
        .filter(|value| !value.is_empty())
        .ok_or("AETHER_ENGINE_HOST is required")?;
    let output = Command::new(&path)
        .output()
        .map_err(|error| format!("Servo host could not start: {error}"))?;
    if !output.status.success() {
        return Err(format!("Servo host exited with {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains("Aether: Servo lifecycle smoke completed") {
        return Err("Servo host did not report completed lifecycle".into());
    }
    println!("Aether: GPUI launcher reached Servo host; host exited successfully");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, path::Path};

    #[test]
    fn local_split_requires_an_explicit_standalone_host_option() {
        let parse = |args: &[&str]| {
            local_split_path(
                &args
                    .iter()
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(parse(&[]), Ok(None));
        assert_eq!(parse(&["--left-sidebar-preview"]), Ok(None));
        assert_eq!(
            parse(&["--local-split-preview", "owned host"]),
            Ok(Some(std::path::PathBuf::from("owned host")))
        );
        assert!(parse(&["--local-split-preview"]).is_err());
        assert!(parse(&["--local-split-preview", ""]).is_err());
        assert!(parse(&["--local-split-preview", "--local-split-preview"]).is_err());
        assert!(parse(&["--left-sidebar-preview", "--local-split-preview", "host"]).is_err());
    }

    #[test]
    fn windows_developer_build_invokes_the_staging_script_with_the_same_profile() {
        let project_root = Path::new("checkout with spaces");
        let script = project_root.join("scripts/dev/build-windows-engine.ps1");
        for release in [false, true] {
            let command = windows_engine_host_build_command(project_root, release);
            assert_eq!(command.get_program(), OsStr::new("pwsh"));
            let mut expected = ["-NoLogo", "-NoProfile", "-NonInteractive", "-File"]
                .into_iter()
                .map(OsStr::new)
                .collect::<Vec<_>>();
            expected.push(script.as_os_str());
            if release {
                expected.push(OsStr::new("-Release"));
            }
            assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn windows_bundle_requires_both_nonempty_dlls_beside_the_host() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "aether-angle-bundle-test-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&directory).unwrap();
        let host = directory.join("aether-engine-host.exe");
        let missing = check_windows_engine_bundle(&host);
        std::fs::write(directory.join("libEGL.dll"), b"fixture").unwrap();
        std::fs::write(directory.join("libGLESv2.dll"), b"").unwrap();
        let incomplete = check_windows_engine_bundle(&host);
        std::fs::write(directory.join("libGLESv2.dll"), b"fixture").unwrap();
        let complete = check_windows_engine_bundle(&host);
        std::fs::remove_dir_all(directory).unwrap();
        assert!(missing.unwrap_err().contains("libEGL.dll"));
        assert!(incomplete.unwrap_err().contains("libGLESv2.dll"));
        assert!(complete.is_ok());
    }

    #[test]
    fn engine_host_fallback_build_only_uses_default_features() {
        let manifest = Path::new("apps/engine-host/Cargo.toml");
        let debug_args = [
            OsStr::new("build"),
            OsStr::new("--locked"),
            OsStr::new("--manifest-path"),
            manifest.as_os_str(),
        ];
        for release in [false, true] {
            let mut expected = debug_args.to_vec();
            if release {
                expected.push(OsStr::new("--release"));
            }
            let command = engine_host_build_command(manifest, release);
            assert_eq!(command.get_program(), OsStr::new("cargo"));
            assert_eq!(command.get_args().collect::<Vec<_>>(), expected);
        }
    }
}
