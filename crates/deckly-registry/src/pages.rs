//! The Marketplace as a website, next to the catalog: a home page, a page for
//! each category, `plugins/<id>/` with everything about a plugin, and
//! `install/<id>/`, where the button "Install in Deckly" of a README leads.
//!
//! GitHub removes `deckly:` links from READMEs, so the button needs a page in
//! between. That page opens the link by itself, without a script, so the
//! button is one click for who has Deckly. A browser that finds no program for
//! the link stays on the page, which then says where to get Deckly. The other
//! pages open nothing by themselves.
//!
//! Everything can be read without scripts. `pages/site.js` adds the search,
//! which only hides cards of the page, and a hint when Deckly does not open;
//! `pages/theme.js` the choice between light and dark.
//!
//! The pages are not signed and Deckly never reads them. A link names only a
//! plugin's ID; what Deckly then shows and installs comes from the signed
//! catalog. All texts are written by publishers, so everything is escaped.

mod home;
mod plugin;
mod thumbnail;

use crate::read;
use deckly_catalog::limits::{MAX_CATALOG_BYTES, MAX_DETAILS_BYTES};
use deckly_catalog::{Badge, CATALOG_FILE, Catalog, Details, Image, Listing, Release, sha256};
use semver::Version;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The first Deckly that opens `deckly://install/` links.
const FIRST_DECKLY: Version = Version::new(0, 0, 7);
const ADDRESS: &str = "https://deckly-app.github.io/marketplace/";
const GET_DECKLY: &str = "https://github.com/deckly-app/Deckly#install";
const MAKE_A_PLUGIN: &str = "https://deckly-app.github.io/Deckly/";
const REPORT: &str = "https://github.com/deckly-app/marketplace/issues/new/choose";
const HOME: &str = "index.html";
const PLUGINS: &str = "plugins";
const INSTALL: &str = "install";
const CATEGORIES: &str = "categories";
const BUTTONS: &str = "buttons";
/// The style, the script and the small pictures of the pages.
const WEB: &str = "web";
const STYLE: &str = include_str!("pages/site.css");
const SCRIPT: &str = include_str!("pages/site.js");
const THEME: &str = include_str!("pages/theme.js");

/// The pictures for READMEs. They keep their addresses for good: READMEs of
/// other people refer to them.
const PICTURES: [(&str, &str); 4] = [
    (
        "install-in-deckly.svg",
        include_str!("pages/install-in-deckly.svg"),
    ),
    (
        "download-for-deckly.svg",
        include_str!("pages/download-for-deckly.svg"),
    ),
    (
        "download-for-deckly-dark.svg",
        include_str!("pages/download-for-deckly-dark.svg"),
    ),
    ("deckly.svg", include_str!("pages/deckly.svg")),
];

/// Writes the website for the `generated` catalog to `site`, in place of the
/// one of the publication before, and returns the number of plugins.
/// The images it shows have to be in `site` already.
pub fn write(generated: &Path, site: &Path) -> Result<usize, String> {
    let fail = |path: &Path, e: String| format!("{}: {e}", path.display());
    let path = generated.join(CATALOG_FILE);
    let bytes = read::file(&path, MAX_CATALOG_BYTES).map_err(|e| fail(&path, e))?;
    let catalog = Catalog::parse(&bytes)?;
    // Everything is read and made before the site changes.
    let mut plugins = Vec::new();
    for (listing, standing) in all(&catalog) {
        let Some(release) = listing.releases.iter().max_by_key(|r| &r.version) else {
            continue;
        };
        let path = generated.join(release.details.details_path());
        let bytes = read::file(&path, MAX_DETAILS_BYTES).map_err(|e| fail(&path, e))?;
        let details: Details =
            serde_json::from_slice(&bytes).map_err(|e| fail(&path, e.to_string()))?;
        plugins.push(Plugin {
            listing,
            release,
            details,
            standing,
        });
    }
    plugins.sort_by_cached_key(|p| (p.release.name.to_lowercase(), &p.listing.id));

    // By path relative to the site.
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut thumbnails = BTreeMap::new();
    for plugin in plugins.iter().filter(|p| p.shown()) {
        let Some(image) = plugin.card_picture() else {
            continue;
        };
        match thumbnail::make(&generated.join(image.path())) {
            Ok(jpeg) => {
                let path = format!("{WEB}/{}.jpg", image.sha256);
                files.insert(path.clone(), jpeg);
                thumbnails.insert(image.sha256.as_str(), path);
            }
            // The card shows the whole picture then. A picture must not keep
            // a revocation from being published.
            Err(e) => eprintln!("no small picture for {}: {e}", plugin.listing.id),
        }
    }
    let categories = home::categories(&plugins);
    let mut page = |path: String, html: String| files.insert(path, html.into_bytes());
    page(
        HOME.into(),
        home::page(&plugins, &categories, None, &thumbnails),
    );
    for category in &categories {
        page(
            format!("{CATEGORIES}/{}/{HOME}", category.slug),
            home::page(&plugins, &categories, Some(category), &thumbnails),
        );
    }
    for plugin in &plugins {
        // The catalog was checked: an ID is one plain folder name.
        let id = &plugin.listing.id;
        page(
            format!("{PLUGINS}/{id}/{HOME}"),
            plugin::page(plugin, &plugins, &categories),
        );
        page(
            format!("{INSTALL}/{id}/{HOME}"),
            plugin::install_page(plugin),
        );
    }
    for (name, svg) in PICTURES {
        files.insert(format!("{BUTTONS}/{name}"), svg.into());
    }
    files.insert(format!("{WEB}/site.css"), STYLE.into());
    files.insert(format!("{WEB}/site.js"), SCRIPT.into());
    files.insert(format!("{WEB}/theme.js"), THEME.into());

    // Nothing is written through a link, and nothing changes if there is one.
    read::folder(site).map_err(|e| fail(site, e))?;
    let folders = [PLUGINS, INSTALL, CATEGORIES, BUTTONS, WEB].map(|name| site.join(name));
    let there = |path: &Path| fs::symlink_metadata(path).is_ok();
    for dir in folders.iter().filter(|dir| there(dir)) {
        read::folder(dir).map_err(|e| fail(dir, e))?;
    }
    let home = site.join(HOME);
    if fs::symlink_metadata(&home).is_ok_and(|m| !m.is_file()) {
        return Err(fail(&home, "is not a file".into()));
    }
    for dir in folders.iter().filter(|dir| there(dir)) {
        fs::remove_dir_all(dir).map_err(|e| fail(dir, e.to_string()))?;
    }
    for (name, bytes) in &files {
        let path = site.join(name);
        let written = match path.parent() {
            Some(dir) => fs::create_dir_all(dir),
            None => Ok(()),
        };
        written
            .and_then(|()| fs::write(&path, bytes))
            .map_err(|e| fail(&path, e.to_string()))?;
    }
    Ok(plugins.len())
}

/// A plugin as its newest release describes it.
struct Plugin<'a> {
    listing: &'a Listing,
    release: &'a Release,
    details: Details,
    standing: Standing<'a>,
}

impl Plugin<'_> {
    /// Whether it has a card. An unlisted plugin has only its page.
    fn shown(&self) -> bool {
        !matches!(self.standing, Standing::Unlisted(_))
    }

    fn card_picture(&self) -> Option<&Image> {
        let details = &self.details;
        details.screenshots.first().or(details.banner.as_ref())
    }

    /// The systems it has a program for: the word for the search, and the name.
    fn systems(&self) -> Vec<(&'static str, &'static str)> {
        let has = |os: &str| {
            let targets = self.release.packages.iter().flat_map(|p| &p.targets);
            targets.into_iter().any(|t| t.target.contains(os))
        };
        SYSTEMS
            .iter()
            .filter(|(os, _, _)| has(os))
            .map(|(_, word, name)| (*word, *name))
            .collect()
    }
}

/// Part of the target triple, the word for the search, and the name.
const SYSTEMS: [(&str, &str, &str); 3] = [
    ("windows", "windows", "Windows"),
    ("darwin", "macos", "macOS"),
    ("linux", "linux", "Linux"),
];

/// What the maintainers decided about a plugin.
enum Standing<'a> {
    Listed,
    /// Shown in Deckly, but not to be installed now, and why.
    Suspended(&'a str),
    /// No new installs, and why.
    Unlisted(&'a str),
}

fn all(catalog: &Catalog) -> impl Iterator<Item = (&Listing, Standing<'_>)> {
    let listed = catalog.listings.iter().map(|l| (l, Standing::Listed));
    let suspended = catalog.suspended.iter();
    let unlisted = catalog.unlisted.iter();
    listed
        .chain(suspended.map(|w| (&w.listing, Standing::Suspended(&w.reason))))
        .chain(unlisted.map(|w| (&w.listing, Standing::Unlisted(&w.reason))))
}

fn badge(plugin: &Plugin) -> &'static str {
    match plugin.listing.badge {
        Badge::Deckly => "<span class=\"badge deckly\">Deckly</span>",
        Badge::Community => "<span class=\"badge\">Community</span>",
    }
}

/// What a page is about, for its head.
struct Head<'a> {
    title: &'a str,
    description: &'a str,
    /// The page's own address, relative to the site.
    address: &'a str,
    picture: Option<&'a Image>,
    /// More elements, as HTML.
    more: &'a str,
}

/// A whole page. `up` leads from the page to the site's root.
fn document(head: &Head, up: &str, body: &str) -> String {
    let title = escape(head.title);
    let description = escape(head.description);
    let picture = head.picture.map_or_else(String::new, |image| {
        format!(
            "<meta property=\"og:image\" content=\"{ADDRESS}{}\">\n\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\n",
            image.path()
        )
    });
    // A new version has a new address, so that no old copy is used with it.
    let version = |text: &str| sha256(text.as_bytes()).get(..12).map(String::from);
    let (style, script, theme) = (
        version(STYLE).unwrap_or_default(),
        version(SCRIPT).unwrap_or_default(),
        version(THEME).unwrap_or_default(),
    );
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
<title>{title}</title>
<meta name="description" content="{description}">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:url" content="{ADDRESS}{address}">
{picture}{more}<link rel="icon" href="{up}{BUTTONS}/deckly.svg">
<script src="{up}{WEB}/theme.js?v={theme}"></script>
<link rel="stylesheet" href="{up}{WEB}/site.css?v={style}">
<script src="{up}{WEB}/site.js?v={script}" defer></script>
</head>
<body>
{body}</body>
</html>
"#,
        address = head.address,
        more = head.more,
    )
}

/// The categories beside the content of a page.
fn frame(categories: &[home::Category], here: Option<&str>, up: &str, content: &str) -> String {
    let row = |address: &str, label: &str, count: usize| {
        let current = match here == Some(address) {
            true => " aria-current=\"page\"",
            false => "",
        };
        format!(
            "<li><a href=\"{up}{address}\"{current}>{}<span>{count}</span></a></li>\n",
            escape(label)
        )
    };
    let mut rows = String::new();
    for category in categories {
        rows.push_str(&row(&category.address(), &category.label, category.count));
    }
    let total = categories.first().map_or(0, |c| c.total);
    format!(
        r#"<div class="shell">
<nav class="side" aria-label="Categories"><div class="stay">
<a class="home" href="{up}./"><img src="{up}{BUTTONS}/deckly.svg" width="40" height="40" alt=""><span><b>Deckly</b> Marketplace</span></a>
<ul>
{everything}{rows}</ul>
<div class="themes" role="group" aria-label="Theme" hidden>
<button type="button" data-choose="auto" aria-pressed="true">Auto</button>
<button type="button" data-choose="light" aria-pressed="false">Light</button>
<button type="button" data-choose="dark" aria-pressed="false">Dark</button>
</div>
</div></nav>
<main>
{content}<footer>Deckly is an unofficial, open-source app. It is not made or supported by Elgato. <a href="{GET_DECKLY}">Get Deckly</a> <a href="{MAKE_A_PLUGIN}">Make a plugin</a> <a href="{REPORT}">Report a plugin</a></footer>
</main>
</div>
"#,
        everything = row("./", "All plugins", total),
    )
}

/// Text for HTML, also inside quotes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // They could hide text or show it in another order.
            '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_cannot_become_markup() {
        assert_eq!(
            escape("<script>\"&'\n</script>"),
            "&lt;script&gt;&quot;&amp;&#39; &lt;/script&gt;"
        );
        assert_eq!(escape("Dice\u{202E}yb\u{2066}\u{200B}"), "Diceyb");
    }

    #[test]
    fn pictures_need_nothing_from_outside() {
        for (name, svg) in PICTURES {
            assert!(svg.starts_with("<svg "), "{name}");
            for outside in ["<text", "<script", "href", "url(", "font"] {
                assert!(!svg.contains(outside), "{name} has {outside}");
            }
        }
    }

    #[test]
    fn the_style_and_script_load_nothing() {
        for outside in ["url(", "@import", "http:", "https:", "fetch", "innerHTML"] {
            for text in [STYLE, SCRIPT, THEME] {
                assert!(!text.contains(outside), "{outside}");
            }
        }
    }
}
