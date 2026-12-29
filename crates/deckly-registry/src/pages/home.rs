//! The home page and the pages of the categories: cards to search in.

use super::{CATEGORIES, Head, Plugin, Standing, badge, document, escape, frame};
use deckly_catalog::sha256;
use std::collections::{BTreeMap, BTreeSet};

/// A category with at least one plugin that is shown.
pub struct Category {
    /// Its name in lower case: plugins may write it differently.
    key: String,
    pub label: String,
    /// Its folder on the site.
    pub slug: String,
    pub count: usize,
    /// How many plugins are shown in all categories together.
    pub total: usize,
}

impl Category {
    /// Its page, relative to the site.
    pub fn address(&self) -> String {
        format!("{CATEGORIES}/{}/", self.slug)
    }

    fn has(&self, plugin: &Plugin) -> bool {
        let mut names = plugin.release.categories.iter();
        names.any(|c| c.to_lowercase() == self.key)
    }
}

pub fn categories(plugins: &[Plugin]) -> Vec<Category> {
    let shown = || plugins.iter().filter(|p| p.shown());
    let mut labels = BTreeMap::new();
    for name in shown().flat_map(|p| &p.release.categories) {
        labels.entry(name.to_lowercase()).or_insert(name);
    }
    let mut taken = BTreeSet::new();
    let mut all = Vec::new();
    for (key, name) in labels {
        let mut slug = slug(&key);
        if slug.is_empty() || taken.contains(&slug) {
            // Not a number: that would change with the other categories.
            slug = sha256(key.as_bytes());
        }
        taken.insert(slug.clone());
        let mut letters = name.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string());
        let mut category = Category {
            key,
            label: first.unwrap_or_default() + letters.as_str(),
            slug,
            count: 0,
            total: shown().count(),
        };
        category.count = shown().filter(|p| category.has(p)).count();
        all.push(category);
    }
    all
}

/// The ASCII letters and digits of `key`, with a dash between words.
fn slug(key: &str) -> String {
    let words = key.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
    words.join("-")
}

/// The cards of `category`, or of every plugin.
pub fn page(
    plugins: &[Plugin],
    categories: &[Category],
    category: Option<&Category>,
    thumbnails: &BTreeMap<&str, String>,
) -> String {
    let up = if category.is_some() { "../../" } else { "" };
    let title = category.map_or("All plugins", |c| &c.label);
    let shown = plugins.iter().filter(|p| p.shown());
    let shown: Vec<_> = shown
        .filter(|p| category.is_none_or(|c| c.has(p)))
        .collect();
    let cards: String = shown.iter().map(|p| card(p, up, thumbnails)).collect();
    let count = match shown.len() {
        1 => "1 plugin".into(),
        n => format!("{n} plugins"),
    };
    let content = format!(
        r#"<div class="tools" id="tools" hidden>
<label class="find"><svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="8.5" cy="8.5" r="5.5"/><path d="m13 13 4.5 4.5"/></svg>
<input id="search" type="search" placeholder="Search plugins and actions" aria-label="Search plugins and actions" autocomplete="off" maxlength="200"></label>
<div class="systems" role="group" aria-label="System">
<button type="button" data-system="" aria-pressed="true">All</button>
<button type="button" data-system="windows" aria-pressed="false">Windows</button>
<button type="button" data-system="macos" aria-pressed="false">macOS</button>
<button type="button" data-system="linux" aria-pressed="false">Linux</button>
</div>
</div>
<div class="title"><h1 id="title">{title}</h1><p id="count" role="status">{count}</p></div>
<div class="cards" id="cards">
{cards}</div>
<p class="none" id="none"{hidden}>No plugin found.</p>
"#,
        title = escape(title),
        hidden = if shown.is_empty() { "" } else { " hidden" },
    );
    let address = category.map(Category::address);
    let head = Head {
        title: &match category {
            Some(c) => format!("{} - Deckly Marketplace", c.label),
            None => "Deckly Marketplace".into(),
        },
        description: "Free, open-source plugins for Deckly, the unofficial app for Stream Deck \
                      hardware on Windows, macOS and Linux.",
        address: address.as_deref().unwrap_or_default(),
        picture: None,
        more: "",
    };
    let here = address.as_deref().unwrap_or("./");
    document(&head, up, &frame(categories, Some(here), up, &content))
}

fn card(plugin: &Plugin, up: &str, thumbnails: &BTreeMap<&str, String>) -> String {
    let (listing, release) = (plugin.listing, plugin.release);
    let id = escape(&listing.id);
    let name = escape(&release.name);
    let icon = release.icon.path();
    let picture = match plugin.card_picture() {
        Some(image) => {
            let small = thumbnails.get(image.sha256.as_str());
            let path = small.cloned().unwrap_or_else(|| image.path());
            format!(
                "<img class=\"picture\" src=\"{up}{path}\" width=\"640\" height=\"360\" \
                 loading=\"lazy\" alt=\"\">"
            )
        }
        None => format!(
            "<span class=\"picture\"><img src=\"{up}{icon}\" width=\"96\" height=\"96\" \
             loading=\"lazy\" alt=\"\"></span>"
        ),
    };
    // The same texts as `Catalog::search`, one to a line: a word of the
    // search has to be inside one of them.
    let texts = [
        &listing.id,
        &listing.publisher.name,
        &release.name,
        &release.summary,
    ];
    let actions = || release.actions.iter().map(|a| &a.name);
    let texts = texts
        .into_iter()
        .chain(&release.categories)
        .chain(&release.tags)
        .chain(actions());
    let lines = |texts: Vec<String>| texts.join("&#10;");
    let texts = lines(texts.map(|t| escape(&t.to_lowercase())).collect());
    let actions = lines(actions().map(|a| escape(a)).collect());
    let (words, systems): (Vec<_>, Vec<_>) = plugin.systems().into_iter().unzip();
    let paused = match plugin.standing {
        Standing::Suspended(_) => "<p class=\"paused\">Paused by the maintainers</p>\n",
        Standing::Listed | Standing::Unlisted(_) => "",
    };
    format!(
        r#"<a class="card" href="{up}plugins/{id}/" data-name="{name}" data-texts="{texts}" data-actions="{actions}" data-systems="{words}">
{picture}
<div class="about">
<div class="top"><img class="icon" src="{up}{icon}" width="52" height="52" loading="lazy" alt="">{badge}</div>
<h2>{name}</h2>
<p class="by">{publisher}</p>
<p class="summary">{summary}</p>
{paused}<p class="runs">{systems}</p>
</div>
</a>
"#,
        words = words.join(" "),
        badge = badge(plugin),
        publisher = escape(&listing.publisher.name),
        summary = escape(&release.summary),
        systems = systems.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn a_category_becomes_one_plain_folder_name() {
        assert_eq!(slug("smart home"), "smart-home");
        assert_eq!(slug("../audio & video/"), "audio-video");
        assert_eq!(slug("игры"), "");
    }
}
