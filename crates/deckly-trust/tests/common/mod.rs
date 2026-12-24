//! A client with its state folder, and a host that serves what a disposable
//! authority signed.
#![allow(dead_code)]

use deckly_trust::testing::{Authority, Edition, Files};
use deckly_trust::{Fresh, Snapshot, Store, TrustRoot};
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

/// The catalog that the real generator makes of the fixture registry.
pub fn fixture() -> Vec<u8> {
    let registry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/registry");
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("out");
    deckly_registry::write(&deckly_registry::load(&registry).unwrap(), &out).unwrap();
    std::fs::read(out.join("catalog.json")).unwrap()
}

/// A valid catalog that differs from the fixture.
pub fn empty() -> Vec<u8> {
    br#"{"format":1,"listings":[]}"#.to_vec()
}

pub const HOUR: Duration = Duration::from_secs(60 * 60);
pub const DAY: Duration = Duration::from_secs(24 * 60 * 60);

thread_local! {
    /// How far this test's computer clock is ahead, and behind.
    static WRONG: Cell<(Duration, Duration)> = const { Cell::new((Duration::ZERO, Duration::ZERO)) };
}

pub fn set_clock_ahead(by: Duration) {
    WRONG.set((by, Duration::ZERO));
}

pub fn set_clock_behind(by: Duration) {
    WRONG.set((Duration::ZERO, by));
}

fn clock() -> SystemTime {
    let (ahead, behind) = WRONG.get();
    SystemTime::now() + ahead - behind
}

/// The host's answer: a file to read, or that there is none.
pub fn serve<'a>(host: &'a Files, path: &str) -> Option<&'a [u8]> {
    host.get(path).map(Vec::as_slice)
}

pub struct Client {
    pub dir: TempDir,
    root: Vec<u8>,
}

impl Client {
    pub fn new(authority: &Authority) -> Self {
        Self {
            dir: TempDir::new().unwrap(),
            root: authority.first_root().to_vec(),
        }
    }

    /// Opened anew for every call, as after a restart.
    pub fn store(&self) -> Store {
        Store::new(
            self.dir.path().join("marketplace"),
            TrustRoot::test(&self.root).unwrap(),
        )
        .with_clock(clock)
    }

    pub fn refresh(&self, host: &Files) -> Result<Fresh, String> {
        self.store().refresh(|path| Ok(serve(host, path)))
    }

    /// What can be browsed without a host.
    #[track_caller]
    pub fn cached(&self) -> Snapshot {
        self.store().cached().unwrap().unwrap()
    }

    #[track_caller]
    pub fn refuses(&self, host: &Files, expected: &str) {
        let result = self.refresh(host).map(|f| f.snapshot().generation());
        assert!(
            result.as_ref().is_err_and(|e| e.contains(expected)),
            "expected {expected:?}, got {result:?}"
        );
    }
}

/// Readable as its own document, but too deep to nest in a JSON record.
pub fn deep_extension() -> serde_json::Value {
    let mut value = serde_json::Value::Null;
    for _ in 0..124 {
        value = serde_json::Value::Array(vec![value]);
    }
    value
}

pub fn edition(generation: u64, catalog: &[u8]) -> Edition {
    Edition::new(generation, catalog)
}

/// Another catalog and other revocations than `edition(1, &fixture())`, so
/// that a client has to load every file.
pub fn all_new(generation: u64) -> Edition {
    let mut edition = edition(generation, &empty());
    edition.revocations = serde_json::to_vec(&serde_json::json!({
        "format": 1,
        "revocations": [{
            "id": "com.example.gone", "version": "0.0.1", "packages": ["9".repeat(64)],
            "reason": "Made up.", "since": "2026-01-02T03:04:05Z"
        }]
    }))
    .unwrap();
    edition
}
