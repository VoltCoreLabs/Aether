use browser_domain::TabId;

fn main() {
    #[cfg(feature = "native-ui")]
    {
        let app: gpui::Application = gpui_platform::headless();
        drop(app);
        println!("Aether: GPUI headless initialization completed");
    }
    let tab = TabId::new(1).expect("initial tab ID must be nonzero");
    println!(
        "Aether {} | domain smoke: TabId({})",
        env!("CARGO_PKG_VERSION"),
        tab.get()
    );
}
