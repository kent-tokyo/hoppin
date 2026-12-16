//! `hoppin` command line interface.

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version") | Some("-V") => println!("hoppin {}", hoppin_core::VERSION),
        _ => {
            println!("hoppin {}", hoppin_core::VERSION);
            println!("Usage: hoppin [--version]");
        }
    }
}
