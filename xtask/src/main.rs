//! Repository checks. Run them with `cargo xtask check`.

mod copies;

use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, ExitCode};

const USAGE: &str = "\
Usage: cargo xtask <command>

  check                Run formatting, Clippy, the tests, the builds of `features`
                       and `cargo deny check`
  check --no-licenses  The same without the last two. CI runs them once and not on
                       each system.
  features             Test the crates without each of their features
  copies               Compare the changed copies in vendor/ with crates.io. CI runs
                       it once a week. It needs curl and the network.

`cargo deny` is a program of its own: cargo install --locked cargo-deny@0.22.2";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
    let result = match arguments.as_slice() {
        ["check"] => code().and_then(|()| features()).and_then(|()| licenses()),
        ["check", "--no-licenses"] => code(),
        ["features"] => features(),
        ["copies"] => copies::run(root()),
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
    // `features` has the checks without `svg`.
    let all = "--workspace --features uturis-picture/svg,uturis-picture/heic --locked";
    cargo(&format!(
        "clippy {all} --all-targets --no-deps -- -D warnings"
    ))?;
    cargo(&format!("test {all}"))
}

/// A program can leave out the drawings, the decoders of LZMA and Zstandard for pictures, one of them
/// or both, and the ciphers for PDF files.
fn features() -> Result<()> {
    for (package, features, test) in [
        ("uturis-picture", "", "tiff"),
        ("uturis-picture", " --features tiff-lzma", "tiff"),
        ("uturis-picture", " --features tiff-zstd", "tiff"),
        (
            "uturis-picture",
            " --features tiff-lzma,tiff-zstd",
            "formats",
        ),
        ("uturis-picture", " --features svg", "svg"),
        ("uturis-picture", " --features heic", "heic"),
        ("uturis-pdf", "", "pages"),
        ("uturis-text", "", "formats"),
    ] {
        let build = format!("--package {package} --locked --no-default-features{features}");
        cargo(&format!(
            "clippy {build} --all-targets --no-deps -- -D warnings"
        ))?;
        cargo(&format!("test {build} --test {test}"))?;
    }
    Ok(())
}

fn licenses() -> Result<()> {
    cargo("deny check").map_err(|error| {
        format!("{error}\n`cargo xtask help` says how to install cargo-deny").into()
    })
}

fn cargo(arguments: &str) -> Result<()> {
    let status = Command::new(cargo_path())
        .args(arguments.split(' '))
        .current_dir(root())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo {arguments} failed: {status}").into())
    }
}

fn cargo_path() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

fn root() -> &'static Path {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent();
    root.expect("xtask is a direct child of the root")
}
