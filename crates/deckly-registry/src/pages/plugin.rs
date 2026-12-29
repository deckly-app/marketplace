//! The page of a plugin, and the one that opens it in Deckly.

use super::home::Category;
use super::{
    ADDRESS, BUTTONS, FIRST_DECKLY, GET_DECKLY, Head, INSTALL, PLUGINS, Plugin, Standing, badge,
    document, escape, frame,
};
use deckly_catalog::{Badge, Image, Session};

const UP: &str = "../../";

/// Everything that Deckly shows about the plugin before installing it.
pub fn page(plugin: &Plugin, plugins: &[Plugin], categories: &[Category]) -> String {
    let (release, details) = (plugin.release, &plugin.details);
    let name = escape(&release.name);
    let version = &release.version;
    let picture = |image: &Image, class: &str, alt: &str| {
        format!(
            "<img class=\"{class}\" src=\"{UP}{}\" width=\"{}\" height=\"{}\" alt=\"{alt}\">",
            image.path(),
            image.width,
            image.height
        )
    };
    let banner = details.banner.as_ref().map_or_else(String::new, |image| {
        picture(image, "banner", &format!("{name} on the keys")) + "\n"
    });
    let paragraphs: String = match details.description.trim() {
        "" => release.summary.as_str(),
        text => text,
    }
    .split("\n\n")
    .map(|p| format!("<p>{}</p>\n", lines(p)))
    .collect();
    let mut shots = String::new();
    for (n, image) in details.screenshots.iter().enumerate() {
        let alt = format!("Screenshot {} of {name}", n + 1);
        shots.push_str(&format!(
            "<a href=\"{UP}{}\">{}</a>\n",
            image.path(),
            picture(image, "shot", &alt)
        ));
    }
    if !shots.is_empty() {
        shots = format!("<h2>Screenshots</h2>\n<div class=\"shots\">\n{shots}</div>\n");
    }
    let actions = match release.actions.len() {
        1 => "1 action for your keys".into(),
        n => format!("{n} actions for your keys"),
    };
    let list: String = (release.actions.iter())
        .map(|a| format!("<li>{}</li>\n", escape(&a.name)))
        .collect();
    let changes = match details.changelog.trim() {
        "" => String::new(),
        text => format!("<h2>What's new in {version}</h2>\n<p>{}</p>\n", lines(text)),
    };
    let content = format!(
        r#"<a class="back" href="{UP}./">Back to all plugins</a>
{banner}<div class="head">
<img class="icon" src="{UP}{icon}" width="84" height="84" alt="">
<div class="who">
<h1>{name}</h1>
<p>{badge} by {publisher}, version {version}</p>
</div>
{open}</div>
{notes}<div class="columns">
<div class="text">
{paragraphs}{shots}<h2>{actions}</h2>
<ul class="actions">
{list}</ul>
{changes}{readme}</div>
<aside>
{facts}</aside>
</div>
"#,
        icon = release.icon.path(),
        badge = badge(plugin),
        publisher = escape(&plugin.listing.publisher.name),
        open = open(plugin),
        notes = notes(plugin, plugins),
        readme = readme(plugin),
        facts = facts(plugin),
    );
    let address = format!("{PLUGINS}/{}/", plugin.listing.id);
    let head = Head {
        title: &format!("{} for Deckly", release.name),
        description: &release.summary,
        address: &address,
        picture: details.banner.as_ref().or(plugin.card_picture()),
        more: "",
    };
    document(&head, UP, &frame(categories, None, UP, &content))
}

/// The page for the button in a README. It opens a listed plugin by itself;
/// about any other there is something to read first.
pub fn install_page(plugin: &Plugin) -> String {
    let id = escape(&plugin.listing.id);
    let name = escape(&plugin.release.name);
    let page = format!("{UP}{PLUGINS}/{id}/");
    let (target, content) = match plugin.standing {
        Standing::Listed => (
            format!("deckly://install/{id}"),
            format!(
                "<h1>Opening {name} in Deckly</h1>\n\
                 <p>Nothing is installed until you press Install there. If Deckly does not \
                 open, get it first and then press the button.</p>\n{}\
                 <p><a href=\"{page}\">Read about {name}</a></p>\n",
                open(plugin)
            ),
        ),
        Standing::Suspended(_) | Standing::Unlisted(_) => (
            page.clone(),
            format!(
                "<h1>{name} cannot be installed now</h1>\n\
                 <p><a href=\"{page}\">Read why</a></p>\n"
            ),
        ),
    };
    let body = format!(
        "<main class=\"opening\">\n<img class=\"icon\" src=\"{UP}{}\" width=\"84\" height=\"84\" \
         alt=\"\">\n{content}</main>\n",
        plugin.release.icon.path()
    );
    let address = format!("{INSTALL}/{}/", plugin.listing.id);
    let head = Head {
        title: &format!("{} for Deckly", plugin.release.name),
        description: &plugin.release.summary,
        address: &address,
        picture: plugin.details.banner.as_ref(),
        more: &format!("<meta http-equiv=\"refresh\" content=\"0; url={target}\">\n"),
    };
    document(&head, UP, &body)
}

fn open(plugin: &Plugin) -> String {
    let get = format!("<a class=\"button\" href=\"{GET_DECKLY}\">Get Deckly</a>\n");
    if !matches!(plugin.standing, Standing::Listed) {
        return format!("<div class=\"open\">\n<div class=\"buttons\">\n{get}</div>\n</div>\n");
    }
    let id = escape(&plugin.listing.id);
    let range = &plugin.release.deckly;
    let first = FIRST_DECKLY.max(range.min.clone());
    let below = range.below.as_ref().map_or_else(String::new, |below| {
        format!(", but not {below} or anything newer")
    });
    format!(
        "<div class=\"open\">\n<div class=\"buttons\">\n\
         <a class=\"button main\" id=\"open\" href=\"deckly://install/{id}\">Open in Deckly</a>\n\
         {get}</div>\n\
         <p class=\"needs\">Needs Deckly {first} or newer{below}. You press Install there.</p>\n\
         <p class=\"hint\" id=\"hint\" role=\"status\"></p>\n</div>\n"
    )
}

/// What the maintainers have to say about the plugin.
fn notes(plugin: &Plugin, plugins: &[Plugin]) -> String {
    let mut notes = String::new();
    let mut note = |text: String| notes.push_str(&format!("<p class=\"note\">{text}</p>\n"));
    match plugin.standing {
        Standing::Listed => {}
        Standing::Suspended(why) => note(format!(
            "The maintainers paused this plugin, so it cannot be installed now: {}",
            escape(why)
        )),
        Standing::Unlisted(why) => note(format!(
            "This plugin is not in the Marketplace any more: {}",
            escape(why)
        )),
    }
    if let Some(deprecated) = &plugin.listing.deprecated {
        let instead = deprecated.replacement.as_ref().and_then(|id| {
            let mut listed = plugins
                .iter()
                .filter(|p| matches!(p.standing, Standing::Listed));
            listed.find(|p| p.listing.id == *id)
        });
        let instead = instead.map_or_else(String::new, |p| {
            format!(
                " Use <a href=\"{UP}{PLUGINS}/{}/\">{}</a> instead.",
                escape(&p.listing.id),
                escape(&p.release.name)
            )
        });
        note(format!(
            "This plugin is no longer recommended: {}{instead}",
            escape(&deprecated.reason)
        ));
    }
    notes
}

fn facts(plugin: &Plugin) -> String {
    let (listing, release, details) = (plugin.listing, plugin.release, &plugin.details);
    let mut out = match listing.badge {
        Badge::Community => {
            "<p class=\"trust\"><b>Community plugin</b> It runs with all the rights of your user \
             account. The maintainers looked at this version, but a review cannot promise that \
             it is safe.</p>\n"
        }
        Badge::Deckly => {
            "<p class=\"trust\"><b>Made by the Deckly project</b> It runs with all the rights of \
             your user account, like every plugin.</p>\n"
        }
    }
    .to_owned();
    let mut fact = |title: &str, html: &str| {
        out.push_str(&format!("<h2>{title}</h2>\n{html}\n"));
    };
    let items = |items: Vec<String>, none: &str| match items.is_empty() {
        true => format!("<p>{none}</p>"),
        false => format!("<ul><li>{}</li></ul>", items.join("</li><li>")),
    };
    let access = details.access.iter();
    let access = access.map(|a| format!("{}<small>{}</small>", escape(&a.what), escape(&a.why)));
    fact("Declared access", &items(access.collect(), "None"));
    let services = details.paid_services.iter().map(|s| escape(s));
    fact("Costs", &items(services.collect(), "Free"));
    let targets = release.packages.iter().flat_map(|p| &p.targets);
    let mut systems: Vec<_> = targets.map(|t| system(&t.target, &t.sessions)).collect();
    // In the order of the cards, whatever the package has.
    let place = |name: &String| {
        let mut names = super::SYSTEMS.iter().map(|(_, _, system)| system);
        names.position(|system| name.starts_with(system))
    };
    systems.sort_by_cached_key(|name| (place(name), name.clone()));
    systems.dedup();
    fact("Works on", &items(systems, ""));
    fact("License", &format!("<p>{}</p>", escape(&release.license)));
    fact("Source code", &link(&listing.repository));
    fact("Support", &link(&details.support_url));
    out
}

/// A target triple in words.
fn system(target: &str, sessions: &[Session]) -> String {
    let os = super::SYSTEMS.iter().find(|(os, _, _)| target.contains(os));
    let arch = target.split('-').next().unwrap_or_default();
    let name = match (os, arch) {
        (Some((_, "macos", name)), "aarch64") => format!("{name}, Apple silicon"),
        (Some((_, "macos", name)), "x86_64") => format!("{name}, Intel"),
        (Some((_, _, name)), "aarch64") => format!("{name}, ARM64"),
        (Some((_, _, name)), "x86_64") => format!("{name}, x86-64"),
        _ => escape(target),
    };
    let only = match sessions {
        [Session::X11] => ", only X11",
        [Session::Wayland] => ", only Wayland",
        _ => "",
    };
    name + only
}

/// A checked `https` address.
fn link(address: &str) -> String {
    let shown = address.strip_prefix("https://").unwrap_or(address);
    format!(
        "<p><a href=\"{}\">{}</a></p>",
        escape(address),
        escape(shown)
    )
}

fn lines(text: &str) -> String {
    let lines: Vec<_> = text.trim().lines().map(escape).collect();
    lines.join("<br>\n")
}

/// The line that an author pastes into a README.
fn readme(plugin: &Plugin) -> String {
    if !matches!(plugin.standing, Standing::Listed) {
        return String::new();
    }
    let line = format!(
        "[![Install in Deckly]({ADDRESS}{BUTTONS}/install-in-deckly.svg)]({ADDRESS}{INSTALL}/{}/)",
        plugin.listing.id
    );
    format!(
        "<details>\n<summary>The button for your README</summary>\n<code>{}</code>\n</details>\n",
        escape(&line)
    )
}
