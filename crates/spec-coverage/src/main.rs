mod input;
#[cfg(test)]
#[path = "tests/command.rs"]
mod tests;

use cap_std::{ambient_authority, fs::Dir};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("package must be under crates/");
    run(root)
}

fn run(root: &Path) -> ExitCode {
    let result = Dir::open_ambient_dir(root, ambient_authority())
        .map_err(|_| input::unavailable("cannot read apps/frontend/e2e"))
        .and_then(|repo| input::check(&repo));
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(result) => {
            for error in result.errors {
                eprintln!("::error::{error}");
            }
            ExitCode::from(result.code)
        }
    }
}
