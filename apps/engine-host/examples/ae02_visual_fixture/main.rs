//! CI-only local Servo page fixture for the owned AE02 window capture.
#[path = "../../src/page_server.rs"]
mod page_server;
#[path = "../../src/split_stream.rs"]
mod split_stream;
#[path = "../../src/local_pages.rs"]
mod stock_pages;
#[path = "../../src/viewport_budget.rs"]
mod viewport_budget;

mod local_pages;

fn main() -> std::io::Result<()> {
    if !std::env::args_os().skip(1).eq(["--stream", "--split-v2"]) {
        return Err(std::io::Error::other(
            "AE02 visual fixture requires --stream --split-v2",
        ));
    }
    // The fixture only accepts the legacy split arguments above; it must
    // retain the corresponding preview budget even if the host offers more.
    let profile = viewport_budget::ViewportProfile::from_split_tail(std::iter::empty())?;
    split_stream::run(profile)
}
