//! packctl: publishes and validates the Launcraft modpack.

use std::process::ExitCode;

const USAGE: &str = "usage: packctl <add|remove|update|check|publish>";

fn main() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
