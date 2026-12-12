use browser_domain::TabId;

fn main() {
    let tab = TabId::new(1).expect("initial tab ID must be nonzero");
    println!(
        "Aether {} | domain smoke: TabId({})",
        env!("CARGO_PKG_VERSION"),
        tab.get()
    );
}
