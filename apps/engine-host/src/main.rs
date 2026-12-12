fn main() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("failed to install the TLS provider");
    let engine = servo::ServoBuilder::default().build();
    engine.spin_event_loop();
    drop(engine);
    println!("Aether: Servo lifecycle smoke completed");
}
