use browser_domain::TabId;
use std::process::Command;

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
    window::run(tab);
    #[cfg(not(feature = "native-ui"))]
    println!(
        "Aether {} | domain smoke: TabId({})",
        env!("CARGO_PKG_VERSION"),
        tab.get()
    );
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
