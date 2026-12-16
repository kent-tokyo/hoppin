//! `hoppin` command line interface.

mod replace_plan;

use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  hoppin --version
  hoppin replace-plan [options] <files...>   (see `hoppin replace-plan --help`)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("hoppin {}", hoppin_core::VERSION);
            ExitCode::SUCCESS
        }
        Some("replace-plan") => match replace_plan::run(&args[1..]) {
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            println!("hoppin {}", hoppin_core::VERSION);
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
    }
}
