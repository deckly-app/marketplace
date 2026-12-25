//! Reading a host the way Deckly does, with Deckly's own client and the root
//! that is built into it: before a site is deployed from its folder, and
//! afterwards from its address.

use crate::files::{self, MAX_DOCUMENT_BYTES};
use crate::offline::Offline;
use crate::pinned;
use crate::publication::timestamp_version;
use deckly_catalog::limits::MAX_CATALOG_BYTES;
use deckly_catalog::{Client, Offer};
use deckly_trust::{Snapshot, Store};
use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const TIMESTAMP: &str = "trust/timestamp.json";
/// Between two attempts while a host does not serve the new site yet.
const PAUSE: Duration = Duration::from_secs(20);

/// Where a site is read from.
#[derive(Clone, Debug)]
pub enum Site {
    Folder(PathBuf),
    /// Its base address, with a slash at the end.
    Address(String),
}

impl Site {
    /// An `https` address, or else a folder.
    pub fn parse(text: &std::ffi::OsStr) -> Result<Self, String> {
        let address = text.to_str().filter(|text| text.contains("://"));
        let Some(address) = address else {
            return Ok(Self::Folder(text.into()));
        };
        let allowed = address.starts_with("https://")
            // The tests' host.
            || cfg!(feature = "test-trust") && address.starts_with("http://127.0.0.1:");
        if !allowed || address.contains(['?', '#', '@']) {
            return Err(format!("{address} is not a plain https address"));
        }
        Ok(Self::Address(format!("{}/", address.trim_end_matches('/'))))
    }

    /// The file at `path`, or `None` when the site says that there is none.
    fn read(&self, path: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
        let plain = path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        });
        if !plain {
            return Err(format!("{path:?} is not a plain path"));
        }
        match self {
            Self::Folder(dir) => files::read(&dir.join(path), max),
            Self::Address(base) => download(&format!("{base}{path}"), max),
        }
    }
}

/// Asks with the header that Deckly sends, and follows no redirect.
fn download(address: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{address}: {e}");
    let dir = TempDir::new().map_err(|e| fail(&e))?;
    let body = dir.path().join("body");
    let run = Command::new("curl")
        // First, so that no settings of the user count.
        .arg("--disable")
        .args(["--silent", "--show-error", "--globoff"])
        .args([
            "--proto",
            if cfg!(feature = "test-trust") {
                "=http,https"
            } else {
                "=https"
            },
        ])
        .args(["--connect-timeout", "20", "--max-time", "120"])
        .args(["--max-filesize", &max.to_string()])
        .args(["--header", "Cache-Control: no-cache"])
        .args(["--write-out", "%{http_code}", "--output"])
        .arg(&body)
        .arg(address)
        .output()
        .map_err(|e| fail(&format!("curl did not start: {e}")))?;
    if !run.status.success() {
        let text = String::from_utf8_lossy(&run.stderr);
        return Err(fail(&format!("{:.200}", text.trim())));
    }
    match run.stdout.as_slice() {
        // Without a body there is no file.
        b"200" => Ok(Some(files::read(&body, max)?.unwrap_or_default())),
        b"404" => Ok(None),
        status => Err(fail(&format!("status {}", String::from_utf8_lossy(status)))),
    }
}

/// What to compare the site with.
#[derive(Clone, Debug, Default)]
pub struct Expected {
    /// The site before. A client that has read it has to accept this one.
    pub before: Option<PathBuf>,
    /// The folder that was deployed: the site has to serve this publication.
    pub deployed: Option<PathBuf>,
    /// How long to try again, for a host that needs time.
    pub wait: Duration,
}

/// Reads all that `site` offers: with a client that starts now and one that
/// has read the site before. Returns what to tell the maintainer.
pub fn verify(offline: &Offline, site: &Site, expected: &Expected) -> Result<String, String> {
    offline.check_pinned()?;
    let start = Instant::now();
    loop {
        match attempt(offline, site, expected) {
            Err(_) if start.elapsed() + PAUSE < expected.wait => sleep(PAUSE),
            result => return result,
        }
    }
}

fn attempt(offline: &Offline, site: &Site, expected: &Expected) -> Result<String, String> {
    if let Some(deployed) = &expected.deployed {
        let ours = files::required(&deployed.join(TIMESTAMP), MAX_DOCUMENT_BYTES)?;
        let served = site
            .read(TIMESTAMP, MAX_DOCUMENT_BYTES)?
            .ok_or("the host has no trust/timestamp.json")?;
        if served != ours {
            return Err(format!(
                "the host serves version {} and not {}",
                timestamp_version(&served)?,
                timestamp_version(&ours)?
            ));
        }
    }
    // Clients need every root, one by one, and nobody else reads old ones.
    for (name, bytes) in offline.roots() {
        let path = format!("trust/{name}");
        if site.read(&path, MAX_DOCUMENT_BYTES)?.as_deref() != Some(bytes) {
            return Err(format!("{path} is missing on the site, or is another one"));
        }
    }

    let new = refresh(offline, site, &folder()?).map_err(|e| format!("a new client: {e}"))?;
    let assets = read_assets(&new, site)?;
    let mut text = format!(
        "generation {}, {} plugins, {} revocations, {assets} details and images: accepted by a new client\n",
        new.generation(),
        new.catalog().all().count(),
        new.revocations().revocations.len(),
    );
    if let Some(before) = &expected.before {
        let client = folder()?;
        // It learns the versions even if the site before has expired. With
        // any other problem it would be a new client, and check nothing.
        match refresh(offline, &Site::Folder(before.clone()), &client) {
            Err(e) if e.contains("expired") => {
                text.push_str(&format!("the publication before is not current: {e}\n"));
            }
            Err(e) => return Err(format!("the publication before: {e}")),
            Ok(_) => {}
        }
        let known = refresh(offline, site, &client)
            .map_err(|e| format!("a client that read the publication before: {e}"))?;
        if known.generation() != new.generation() || known.bytes() != new.bytes() {
            return Err("two clients read two generations".into());
        }
        text.push_str("accepted by a client that read the publication before\n");
    }
    Ok(text)
}

fn folder() -> Result<TempDir, String> {
    TempDir::new().map_err(|e| format!("no temporary folder: {e}"))
}

fn refresh(offline: &Offline, site: &Site, client: &TempDir) -> Result<Snapshot, String> {
    let store = Store::new(
        client.path().join("marketplace"),
        pinned(offline.first_root())?,
    );
    // The store has the exact limit of each file.
    let open = |path: &str| Ok(site.read(path, MAX_CATALOG_BYTES)?.map(Cursor::new));
    Ok(store.refresh(open)?.snapshot().clone())
}

/// Loads the details and images of every release. Returns how many.
fn read_assets(snapshot: &Snapshot, site: &Site) -> Result<usize, String> {
    let mut count = 0;
    let mut client = Client::new(|path: &str, max| {
        count += 1;
        site.read(path, max)?
            .ok_or_else(|| format!("{path}: not found"))
    });
    for listing in snapshot.catalog().all() {
        for release in &listing.releases {
            let package = release.packages.first().ok_or("a release has no package")?;
            let details = client.details(&Offer {
                listing,
                release,
                package,
            })?;
            client.image(&release.icon)?;
            for image in details.screenshots.iter().chain(&details.banner) {
                client.image(image)?;
            }
        }
    }
    Ok(count)
}
