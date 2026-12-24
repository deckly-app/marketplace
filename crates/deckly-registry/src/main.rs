//! `deckly-registry`: checks the registry, generates the catalog and puts it
//! with its signed documents on a host.

use deckly_registry::publish::{Publication, read_signed};
use deckly_registry::{load, write};
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: deckly-registry validate <registry>
       deckly-registry generate <registry> <new-folder> [--previous <catalog.json>]
       deckly-registry publish <generated-folder> <signed-folder> <site-folder>";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command, registry] if command == "validate" => load(Path::new(registry)).map(|s| {
            println!(
                "valid: {} plugins, {} approved releases",
                s.plugins, s.releases
            );
        }),
        [command, registry, out] if command == "generate" => generate(registry, out, None),
        [command, registry, out, option, previous]
            if command == "generate" && option == "--previous" =>
        {
            generate(registry, out, Some(previous))
        }
        [command, generated, signed, site] if command == "publish" => {
            publish(generated, signed, site)
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problems) => {
            for problem in problems {
                // Records are untrusted: no line breaks or terminal codes.
                eprintln!("error: {}", problem.replace(char::is_control, "?"));
            }
            ExitCode::FAILURE
        }
    }
}

fn generate(
    registry: &OsString,
    out: &OsString,
    previous: Option<&OsString>,
) -> Result<(), Vec<String>> {
    let snapshot = load(Path::new(registry))?;
    if let Some(previous) = previous {
        snapshot.check_follows(Path::new(previous))?;
    }
    write(&snapshot, Path::new(out)).map_err(|e| vec![e])
}

fn publish(generated: &OsString, signed: &OsString, site: &OsString) -> Result<(), Vec<String>> {
    let signed = read_signed(Path::new(signed)).map_err(|e| vec![e])?;
    let site = Path::new(site);
    let publication = Publication::prepare(Path::new(generated), &signed, site)?;
    let count = publication.uploads().len();
    publication.finish(site).map_err(|e| vec![e])?;
    println!("published: {count} new files");
    Ok(())
}
