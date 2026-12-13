use std::process::Command;

#[test]
fn missing_engine_path_fails_closed() {
    let output = Command::new(env!("CARGO_BIN_EXE_aether"))
        .arg("--engine-smoke")
        .env_remove("AETHER_ENGINE_HOST")
        .output()
        .expect("desktop starts");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("AETHER_ENGINE_HOST"));
}

#[test]
fn invalid_engine_path_fails_closed() {
    let output = Command::new(env!("CARGO_BIN_EXE_aether"))
        .arg("--engine-smoke")
        .env("AETHER_ENGINE_HOST", "definitely-missing-engine-host")
        .output()
        .expect("desktop starts");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Servo host"));
}
