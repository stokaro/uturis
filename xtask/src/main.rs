//! Repository checks. Run them with `cargo xtask check`.

use std::path::Path;
use std::process::{Command, ExitCode};

const USAGE: &str = "\
Usage: cargo xtask <command>

  check                Run formatting, Clippy, the tests and `cargo deny check`
  check --no-licenses  The same without `cargo deny check`. CI runs that once and
                       not on each system, because deny.toml names all of them.

`cargo deny` is a program of its own: cargo install --locked cargo-deny@0.22.2";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let result = match arguments.as_slice() {
        ["check"] => code().and_then(|()| licenses()),
        ["check", "--no-licenses"] => code(),
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn code() -> Result<()> {
    // The copies in vendor/ keep the form of their projects. With `--all`, or without `--no-deps`, these
    // two would look at them too.
    cargo("fmt -- --check")?;
    cargo("clippy --workspace --all-targets --no-deps --locked -- -D warnings")?;
    cargo("test --workspace --locked")?;
    // A program can leave out the ciphers.
    cargo("test --package uturis-pdf --no-default-features --test pages --locked")
}

fn licenses() -> Result<()> {
    cargo("deny check").map_err(|error| {
        format!("{error}\n`cargo xtask help` says how to install cargo-deny").into()
    })
}

fn cargo(arguments: &str) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent();
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(arguments.split(' '))
        .current_dir(root.expect("xtask is a direct child of the root"))
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo {arguments} failed: {status}").into())
    }
}
