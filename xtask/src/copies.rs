//! `cargo xtask copies`: which changed copies in `vendor/` are behind the newest release of their
//! crates.
//!
//! The copies are found and not listed, so a new one cannot be forgotten. AGENTS.md has the rules for
//! them. The command reads the index of crates.io, so it needs the network. It is no part of
//! `cargo xtask check`, and CI runs it once a week.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::Result;

/// The start of the name that each copy has here.
const PREFIX: &str = "uturis-";

/// Copies that are known to be behind, by the start of their names at crates.io, and the issue that
/// brings them up to date. They do not fail the command.
const PLANNED: &[(&str, u32)] = &[];

/// A copy, by the name and the version of the release that it was made from.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Copy {
    name: String,
    version: String,
}

pub fn run(root: &Path) -> Result<()> {
    let mut pairs = Vec::new();
    for copy in copies(root)? {
        let Some(index) = download(&index_address(&copy.name))? else {
            // These pins come from Depaper. Start comparing as soon as the
            // registry has a release. Other missing packages are errors.
            if matches!(
                copy.name.as_str(),
                "craft-pdf" | "gridcraft-engine" | "wordcraft-pdf"
            ) {
                println!(
                    "{} {} has no registry release. See docs/office.md.",
                    copy.name, copy.version
                );
                continue;
            }
            return Err(format!("crates.io has no entry for {}", copy.name).into());
        };
        let newest = newest_release(&index)
            .ok_or_else(|| format!("crates.io has no release of {}", copy.name))?;
        pairs.push((copy, newest));
    }
    let (lines, result) = compare(&pairs, PLANNED);
    for line in lines {
        println!("{line}");
    }
    result
}

/// The crates in `vendor/`.
fn copies(root: &Path) -> Result<Vec<Copy>> {
    let mut copies = Vec::new();
    for entry in fs::read_dir(root.join("vendor"))? {
        let folder = entry?.path();
        if !folder.is_dir() {
            continue;
        }
        let place = folder.display();
        let output = Command::new(crate::cargo_path())
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .arg("--manifest-path")
            .arg(folder.join("Cargo.toml"))
            .stderr(Stdio::inherit())
            .output()?;
        if !output.status.success() {
            return Err(format!("{place} is no crate").into());
        }
        let metadata: Value = serde_json::from_slice(&output.stdout)?;
        let package = &metadata["packages"][0];
        let field = |name| {
            package[name]
                .as_str()
                .ok_or_else(|| format!("{place} has no {name}"))
        };
        let name = field("name")?
            .strip_prefix(PREFIX)
            .ok_or_else(|| format!("the name of the crate in {place} has no {PREFIX}"))?;
        let version = field("version")?;
        if number(version).is_none() {
            return Err(format!("{place} does not have the version of a release").into());
        }
        copies.push(Copy {
            name: name.to_owned(),
            version: version.to_owned(),
        });
    }
    copies.sort();
    Ok(copies)
}

/// A line for each copy with its newest release, and whether all is well.
fn compare(pairs: &[(Copy, String)], planned: &[(&str, u32)]) -> (Vec<String>, Result<()>) {
    let mut lines = Vec::new();
    let mut behind = Vec::new();
    let mut unused = planned.to_vec();
    for (Copy { name, version }, newest) in pairs {
        let line = format!("{name} {version}, newest {newest}");
        let is_planned = |(start, _): &&(&str, u32)| name.starts_with(start);
        if number(version) >= number(newest) {
            lines.push(format!("current  {line}"));
        } else if let Some((_, issue)) = planned.iter().find(is_planned) {
            lines.push(format!("planned  {line}, #{issue}"));
            unused.retain(|(start, _)| !name.starts_with(start));
        } else {
            lines.push(format!("behind   {line}"));
            behind.push(name.as_str());
        }
    }
    let result = if !behind.is_empty() {
        let behind = behind.join(", ");
        Err(format!("behind the newest release: {behind}. AGENTS.md says what to do").into())
    } else if let Some((start, issue)) = unused.first() {
        Err(format!("nothing is behind for {start}, #{issue}. Remove it from PLANNED").into())
    } else {
        Ok(())
    };
    (lines, result)
}

/// Where crates.io lists the releases of a crate.
fn index_address(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    let folder = match name.len() {
        0..=2 => name.len().to_string(),
        3 => format!("3/{}", &name[..1]),
        _ => format!("{}/{}", &name[..2], &name[2..4]),
    };
    format!("https://index.crates.io/{folder}/{name}")
}

fn download(address: &str) -> Result<Option<String>> {
    let output = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--write-out",
            "\n%{http_code}",
        ])
        .args(["--retry", "3", "--max-time", "60", address])
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!("{address} cannot be read").into());
    }
    let body = String::from_utf8(output.stdout)?;
    match body.rsplit_once('\n') {
        Some((index, "200")) => Ok(Some(index.to_owned())),
        Some((_, "404")) => Ok(None),
        _ => Err(format!("{address} cannot be read").into()),
    }
}

/// The highest version in the list of a crate, without those that were taken back and those before a
/// release.
fn newest_release(index: &str) -> Option<String> {
    index
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|release| release["yanked"] != true)
        .filter_map(|release| release["vers"].as_str().map(str::to_owned))
        .filter(|version| number(version).is_some())
        .max_by_key(|version| number(version))
}

/// The three numbers of a release. A version such as `1.0.0-beta.2` has none, and what follows a `+`
/// does not count.
fn number(version: &str) -> Option<[u64; 3]> {
    let numbers = version.split('+').next()?;
    let numbers: Vec<_> = numbers.split('.').map(|part| part.parse().ok()).collect();
    numbers
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_release_was_not_taken_back_and_is_no_test_version() {
        let index = r#"{"name":"a","vers":"0.9.0","yanked":false}
{"name":"a","vers":"0.10.1+b2","yanked":false}
{"name":"a","vers":"0.10.2","yanked":true}
{"name":"a","vers":"0.11.0-beta.5","yanked":false}
{"name":"a","vers":"0.10.0","yanked":false}
"#;
        assert_eq!(newest_release(index).as_deref(), Some("0.10.1+b2"));
        assert_eq!(newest_release(""), None);
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(number("9.8.2") < number("9.10.1+changed"));
        assert_eq!(number("0.27.0+changed"), number("0.27.0"));
        for version in ["0.31.0-beta.5", "1.2", "1.2.3.4", ""] {
            assert_eq!(number(version), None, "{version}");
        }
    }

    #[test]
    fn a_copy_that_is_behind_fails_unless_its_update_is_planned() {
        let copy = |name: &str, version: &str| Copy {
            name: name.into(),
            version: version.into(),
        };
        let pairs = [
            (copy("fax", "0.3.0"), "0.3.0".to_owned()),
            (copy("hayro", "0.10.0"), "0.11.0".to_owned()),
            (copy("hayro-font", "0.6.0"), "0.7.0".to_owned()),
        ];
        let check = |planned| {
            let (lines, result) = compare(&pairs, planned);
            (lines, result.map_err(|error| error.to_string()))
        };

        let (lines, result) = check(&[]);
        assert_eq!(
            lines,
            [
                "current  fax 0.3.0, newest 0.3.0",
                "behind   hayro 0.10.0, newest 0.11.0",
                "behind   hayro-font 0.6.0, newest 0.7.0",
            ]
        );
        assert!(result.unwrap_err().contains("hayro, hayro-font"));

        let (lines, result) = check(&[("hayro", 7)]);
        assert_eq!(lines[2], "planned  hayro-font 0.6.0, newest 0.7.0, #7");
        assert_eq!(result, Ok(()));

        assert!(check(&[("hayro-", 7)]).1.unwrap_err().contains("hayro."));
        // An exception does not stay after its update.
        let error = check(&[("hayro", 7), ("fax", 8)]).1.unwrap_err();
        assert!(error.contains("fax, #8"), "{error}");
    }

    #[test]
    fn crates_have_a_place_in_the_index() {
        for (name, place) in [
            ("hayro-syntax", "ha/yr/hayro-syntax"),
            ("Fax", "3/f/fax"),
            ("cc", "2/cc"),
            ("a", "1/a"),
        ] {
            let address = format!("https://index.crates.io/{place}");
            assert_eq!(index_address(name), address);
        }
    }

    #[test]
    fn each_copy_has_the_name_and_the_version_of_its_release() {
        let copies = copies(crate::root()).unwrap();
        let names: Vec<_> = copies.iter().map(|copy| copy.name.as_str()).collect();
        for name in ["hayro", "hayro-font", "hayro-interpret", "hayro-syntax"] {
            assert!(names.contains(&name), "{names:?}");
        }
    }
}
