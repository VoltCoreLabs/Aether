use browser_domain::TabId;
#[cfg(feature = "native-ui")]
use std::path::PathBuf;
use std::process::Command;

#[cfg(all(test, not(feature = "native-ui")))]
mod retained_tab;
#[cfg(feature = "native-ui")]
mod window;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--engine-smoke") {
        if let Err(error) = engine_smoke() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let tab = TabId::new(1).expect("initial tab ID must be nonzero");
    #[cfg(feature = "native-ui")]
    match resolve_engine_host() {
        Ok(engine_host) => window::run(tab, engine_host),
        Err(error) => {
            eprintln!("Не удалось подготовить Servo: {error}");
            std::process::exit(1);
        }
    }
    #[cfg(not(feature = "native-ui"))]
    println!(
        "Aether {} | domain smoke: TabId({})",
        env!("CARGO_PKG_VERSION"),
        tab.get()
    );
}

#[cfg(feature = "native-ui")]
fn resolve_engine_host() -> Result<PathBuf, String> {
    for variable in ["AETHER_ENGINE_HOST", "AETHER_WEBVIEW"] {
        if let Some(path) = std::env::var_os(variable) {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Ok(path);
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
        return Ok(sibling);
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let project_root = manifest_dir
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or("не удалось определить корень проекта")?;
    let target_dir = project_root.join("apps/engine-host/target");
    let manifest = project_root.join("apps/engine-host/Cargo.toml");
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let status = engine_host_build_command(&manifest, profile == "release")
        .env("CARGO_TARGET_DIR", &target_dir)
        .current_dir(project_root.join("apps/engine-host"))
        .status()
        .map_err(|error| format!("не удалось запустить Cargo для Servo: {error}"))?;
    if !status.success() {
        return Err(format!("сборка Servo завершилась с кодом {status}"));
    }
    let executable = format!("aether-engine-host{}", std::env::consts::EXE_SUFFIX);
    let path = target_dir.join(profile).join(executable);
    path.is_file()
        .then_some(path.clone())
        .ok_or_else(|| format!("Cargo не создал {}", path.display()))
}

#[cfg(any(feature = "native-ui", test))]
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
