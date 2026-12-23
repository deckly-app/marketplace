//! `catalog-client`: a test client that browses a generated catalog the way
//! Deckly will: it loads the index and does everything else locally.

use deckly_catalog::{Badge, Client, Host, Offer, Session};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: catalog-client <catalog-folder> search [word...] <host>
       catalog-client <catalog-folder> show <plugin-id> <host>
host:  --target <triple> [--session x11|wayland] --deckly <version> --protocol <number>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match run(&args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, String> {
    let [dir, command, rest @ ..] = args else {
        return Err(USAGE.into());
    };
    let (words, host) = parse_host(rest)?;
    let mut client = Client::new(|path: &str, max: u64| {
        let mut bytes = Vec::new();
        File::open(Path::new(dir).join(path))
            .and_then(|f| f.take(max.saturating_add(1)).read_to_end(&mut bytes))
            .map_err(|e| format!("{path}: {e}"))?;
        Ok(bytes)
    });
    let catalog = client.catalog()?;
    match (command.as_str(), words.as_slice()) {
        ("search", _) => Ok(catalog
            .search(&words.join(" "), &host)
            .iter()
            .map(|o| {
                format!(
                    "{} {} {}\n  {}\n",
                    o.listing.id, o.release.version, o.release.name, o.package.url
                )
            })
            .collect()),
        ("show", [id]) => {
            let listing = catalog
                .listings
                .iter()
                .find(|l| l.id == *id)
                .ok_or_else(|| format!("{id} is not in the catalog"))?;
            let offer = listing
                .offer(&host)
                .ok_or_else(|| format!("no release of {id} works on this computer"))?;
            show(&mut client, &offer)
        }
        _ => Err(USAGE.into()),
    }
}

fn show<F>(client: &mut Client<F>, offer: &Offer) -> Result<String, String>
where
    F: FnMut(&str, u64) -> Result<Vec<u8>, String>,
{
    let Offer {
        listing,
        release,
        package,
    } = offer;
    let details = client.details(offer)?;
    let images: Vec<_> = std::iter::once(&release.icon)
        .chain(&details.screenshots)
        .chain(&details.banner)
        .collect();
    for image in &images {
        client.image(image)?;
    }
    let badge = match listing.badge {
        Badge::Deckly => "deckly",
        Badge::Community => "community",
    };
    let access: String = details
        .access
        .iter()
        .map(|a| format!("  {}: {}\n", a.what, a.why))
        .collect();
    Ok(format!(
        "{} {}\n{} ({badge})\n{}\n\nChanges: {}\nDeclared access:\n{access}\
         Source: {} at {}\nPackage: {}\n  {} bytes, SHA-256 {}\n{} images verified\n",
        release.name,
        release.version,
        listing.publisher.name,
        details.description,
        details.changelog,
        release.source.repository,
        release.source.revision,
        package.url,
        package.bytes,
        package.sha256,
        images.len(),
    ))
}

/// Splits the words from the options that describe the host.
fn parse_host(args: &[String]) -> Result<(Vec<&str>, Host), String> {
    let (mut target, mut session, mut deckly, mut protocol) = (None, None, None, None);
    let mut words = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            words.push(arg.as_str());
            continue;
        }
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        match arg.as_str() {
            "--target" => target = Some(value.clone()),
            "--session" => {
                session = Some(match value.as_str() {
                    "x11" => Session::X11,
                    "wayland" => Session::Wayland,
                    _ => return Err(format!("unknown session {value}")),
                });
            }
            "--deckly" => deckly = Some(value.parse().map_err(|e| format!("--deckly: {e}"))?),
            "--protocol" => protocol = Some(value.parse().map_err(|e| format!("--protocol: {e}"))?),
            _ => return Err(format!("unknown option {arg}\n{USAGE}")),
        }
    }
    let host = Host {
        target: target.ok_or("--target is missing")?,
        session,
        deckly: deckly.ok_or("--deckly is missing")?,
        protocol: protocol.ok_or("--protocol is missing")?,
    };
    Ok((words, host))
}
