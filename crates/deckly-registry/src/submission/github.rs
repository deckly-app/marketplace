//! The questions asked of GitHub. A repository name and a commit in a path
//! have passed the registry's own checks, so they cannot change the path.

use super::outside::{BYTES, Failure, JSON, Outside, RAW};
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// A list of all files of a repository is the largest answer.
const MAX_JSON_BYTES: u64 = 16 * 1024 * 1024;
const MAX_LOCKFILE_BYTES: u64 = 4 * 1024 * 1024;
/// Lock files in one repository.
const MAX_LOCKFILES: usize = 8;

/// One repository, `owner/name`.
pub struct GitHub<'a> {
    pub outside: &'a dyn Outside,
    pub name: &'a str,
}

#[derive(Deserialize)]
pub struct Repository {
    pub id: u64,
    pub full_name: String,
    pub owner: Account,
    pub private: bool,
    pub fork: bool,
    pub archived: bool,
}

#[derive(Deserialize)]
pub struct Account {
    pub id: u64,
}

#[derive(Deserialize)]
pub struct Release {
    pub draft: bool,
    pub prerelease: bool,
    /// GitHub then refuses to change its files.
    #[serde(default)]
    pub immutable: bool,
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
pub struct Asset {
    pub id: u64,
    pub size: u64,
    pub digest: Option<String>,
    pub browser_download_url: String,
}

#[derive(Deserialize)]
struct Tag {
    object: Object,
}

#[derive(Deserialize)]
struct Object {
    sha: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct License {
    license: Option<LicenseName>,
}

#[derive(Deserialize)]
struct LicenseName {
    spdx_id: Option<String>,
}

#[derive(Deserialize)]
struct Tree {
    truncated: bool,
    tree: Vec<TreeEntry>,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
    sha: String,
}

pub fn is_hex(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl GitHub<'_> {
    pub fn json<T: DeserializeOwned>(&self, path: &str) -> Result<T, Failure> {
        let path = format!("repos/{}{path}", self.name);
        let answer = self.outside.github(&path, JSON, MAX_JSON_BYTES)?;
        serde_json::from_slice(&answer)
            .map_err(|e| Failure::NotRun(format!("GitHub's answer is not as expected: {e}")))
    }

    pub fn repository(&self) -> Result<Repository, Failure> {
        self.json("")
    }

    pub fn release(&self, tag: &str) -> Result<Release, Failure> {
        self.json(&format!("/releases/tags/{tag}"))
    }

    /// The commit a tag names.
    pub fn tag(&self, tag: &str) -> Result<String, Failure> {
        let mut object = self.json::<Tag>(&format!("/git/ref/tags/{tag}"))?.object;
        // A tag with a message is an object of its own.
        for _ in 0..4 {
            if !is_hex(&object.sha) {
                break;
            }
            match object.kind.as_str() {
                "commit" => return Ok(object.sha),
                "tag" => {
                    object = self
                        .json::<Tag>(&format!("/git/tags/{}", object.sha))?
                        .object;
                }
                _ => break,
            }
        }
        Err(Failure::NotRun("the tag does not name a commit".into()))
    }

    /// What GitHub takes the licence file at `commit` for, if it knows it.
    pub fn license(&self, commit: &str) -> Result<Option<String>, Failure> {
        let found: License = self.json(&format!("/license?ref={commit}"))?;
        Ok(found
            .license
            .and_then(|l| l.spdx_id)
            .filter(|id| id != "NOASSERTION"))
    }

    pub fn download(&self, asset: &Asset, max: u64) -> Result<Vec<u8>, Failure> {
        let path = format!("repos/{}/releases/assets/{}", self.name, asset.id);
        self.outside.github(&path, BYTES, max)
    }

    /// Every `Cargo.lock` at `commit`, by path. The build's evidence does
    /// not say which folder was built, so all of them count.
    pub fn lockfiles(&self, commit: &str) -> Result<Vec<(String, Vec<u8>)>, Failure> {
        let tree: Tree = self.json(&format!("/git/trees/{commit}?recursive=1"))?;
        if tree.truncated {
            return Err(Failure::NotRun(
                "the repository has too many files for GitHub to list".into(),
            ));
        }
        let locks: Vec<_> = tree
            .tree
            .into_iter()
            .filter(|e| e.path == "Cargo.lock" || e.path.ends_with("/Cargo.lock"))
            .collect();
        if locks.is_empty() {
            return Err(Failure::Missing);
        }
        if locks.len() > MAX_LOCKFILES {
            return Err(Failure::NotRun(format!(
                "the source has more than {MAX_LOCKFILES} Cargo.lock files"
            )));
        }
        locks
            .into_iter()
            .map(|entry| {
                if !entry.mode.starts_with("100") || !is_hex(&entry.sha) {
                    return Err(Failure::NotRun(format!(
                        "{:.200} is not a regular file",
                        entry.path
                    )));
                }
                let path = format!("repos/{}/git/blobs/{}", self.name, entry.sha);
                let bytes = self.outside.github(&path, RAW, MAX_LOCKFILE_BYTES)?;
                Ok((entry.path, bytes))
            })
            .collect()
    }
}
