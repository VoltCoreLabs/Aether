//! CI-only local Servo page fixture for the owned AE02 window capture.
#[path = "../../src/page_server.rs"]
mod page_server;
#[path = "../../src/split_stream.rs"]
mod split_stream;
#[path = "../../src/local_pages.rs"]
mod stock_pages;

mod local_pages;

fn main() -> std::io::Result<()> {
    if !std::env::args_os().skip(1).eq(["--stream", "--split-v2"]) {
        return Err(std::io::Error::other(
            "AE02 visual fixture requires --stream --split-v2",
        ));
    }
    split_stream::run()
}
