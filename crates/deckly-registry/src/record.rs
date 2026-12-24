//! The registry's files as maintainers review them. Unknown fields are
//! errors here: a misspelled restriction must not vanish.

use deckly_catalog::{self as catalog, limits};
use semver::Version;
use serde::Deserialize;

/// `plugins/<id>/plugin.json`: who owns a plugin ID.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub id: String,
    pub badge: catalog::Badge,
    pub publisher: Publisher,
    pub repository: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Review {
    Pending,
    Approved,
    Rejected,
    Superseded,
}

impl Review {
    pub fn text(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Superseded => "superseded",
        }
    }
}

/// `plugins/<id>/releases/<version>.json`: one proposed release and the
/// decision about it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub id: String,
    pub version: Version,
    pub review: Review,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub license: String,
    #[serde(deserialize_with = "limits::categories")]
    pub categories: Vec<String>,
    #[serde(deserialize_with = "limits::tags")]
    pub tags: Vec<String>,
    #[serde(deserialize_with = "limits::actions")]
    pub actions: Vec<Action>,
    pub deckly: DecklyRange,
    pub protocol: u32,
    pub source: Source,
    #[serde(deserialize_with = "limits::packages")]
    pub packages: Vec<Package>,
    pub changelog: String,
    #[serde(deserialize_with = "limits::access")]
    pub access: Vec<Access>,
    #[serde(deserialize_with = "limits::paid_services")]
    pub paid_services: Vec<String>,
    pub support_url: String,
    pub media: Media,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecklyRange {
    pub min: Version,
    pub below: Option<Version>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub repository: String,
    pub revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(deserialize_with = "limits::targets")]
    pub targets: Vec<Target>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub target: String,
    #[serde(default, deserialize_with = "limits::sessions")]
    pub sessions: Vec<catalog::Session>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub what: String,
    pub why: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Media {
    pub icon: Image,
    #[serde(default, deserialize_with = "limits::screenshots")]
    pub screenshots: Vec<Image>,
    pub banner: Option<Image>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// A file in the plugin's `media` folder.
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    /// The rights holder lets the Marketplace store and show a copy.
    pub redistributable: bool,
}

impl Media {
    pub fn images(&self) -> impl Iterator<Item = &Image> {
        std::iter::once(&self.icon)
            .chain(&self.screenshots)
            .chain(&self.banner)
    }
}

impl Image {
    pub fn publish(&self) -> catalog::Image {
        catalog::Image {
            sha256: self.sha256.clone(),
            bytes: self.bytes,
            width: self.width,
            height: self.height,
        }
    }
}

impl Release {
    /// The release as the catalog states it, in one canonical order, with
    /// its details document and that document's bytes.
    pub fn publish(&self) -> Result<(catalog::Release, catalog::Details, Vec<u8>), String> {
        let details = catalog::Details {
            id: self.id.clone(),
            version: self.version.clone(),
            description: self.description.clone(),
            changelog: self.changelog.clone(),
            access: self
                .access
                .iter()
                .map(|a| catalog::Access {
                    what: a.what.clone(),
                    why: a.why.clone(),
                })
                .collect(),
            paid_services: self.paid_services.clone(),
            support_url: self.support_url.clone(),
            screenshots: self.media.screenshots.iter().map(Image::publish).collect(),
            banner: self.media.banner.as_ref().map(Image::publish),
        };
        let document = serde_json::to_vec(&details).map_err(|e| e.to_string())?;

        let mut packages: Vec<_> = self
            .packages
            .iter()
            .map(|p| {
                let mut targets: Vec<_> = p
                    .targets
                    .iter()
                    .map(|t| {
                        let mut sessions = t.sessions.clone();
                        sessions.sort();
                        catalog::Target {
                            target: t.target.clone(),
                            sessions,
                        }
                    })
                    .collect();
                targets.sort_by(|a, b| a.target.cmp(&b.target));
                catalog::Package {
                    url: p.url.clone(),
                    bytes: p.bytes,
                    sha256: p.sha256.clone(),
                    targets,
                }
            })
            .collect();
        packages.sort_by(|a, b| a.url.cmp(&b.url));

        let release = catalog::Release {
            version: self.version.clone(),
            name: self.name.clone(),
            summary: self.summary.clone(),
            license: self.license.clone(),
            categories: sorted(&self.categories),
            tags: sorted(&self.tags),
            actions: self
                .actions
                .iter()
                .map(|a| catalog::Action {
                    id: a.id.clone(),
                    name: a.name.clone(),
                })
                .collect(),
            deckly: catalog::DecklyRange {
                min: self.deckly.min.clone(),
                below: self.deckly.below.clone(),
            },
            protocol: self.protocol,
            source: catalog::Source {
                repository: self.source.repository.clone(),
                revision: self.source.revision.clone(),
            },
            packages,
            icon: self.media.icon.publish(),
            details: catalog::Asset {
                sha256: catalog::sha256(&document),
                bytes: document.len() as u64,
            },
        };
        Ok((release, details, document))
    }
}

fn sorted(list: &[String]) -> Vec<String> {
    let mut list = list.to_vec();
    list.sort();
    list
}
