use std::process::Command;

#[test]
fn starts_and_stops_servo_in_its_own_process() {
    let output = Command::new(env!("CARGO_BIN_EXE_aether-engine-host"))
        .output()
        .expect("engine host could not start");
    assert!(
        output.status.success(),
        "host exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Aether: Servo lifecycle smoke completed")
    );
}
