use browser_domain::TabId;

#[cfg(feature = "native-ui")]
mod window;

fn main() {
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
