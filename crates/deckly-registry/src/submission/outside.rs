//! Everything a check needs from outside the registry, behind one small
//! boundary: tests answer with fixtures and need no network.

use deckly_verify_build::{Expected, Provenance, verify_package};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

/// Why there is no answer. The two are never mixed up: something that does
/// not exist is the author's to fix, a check that could not run is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Missing,
    NotRun(String),
}

pub const JSON: &str = "application/vnd.github+json";
/// A blob's bytes instead of JSON about it.
pub const RAW: &str = "application/vnd.github.raw+json";
/// A release file's bytes instead of JSON about it.
pub const BYTES: &str = "application/octet-stream";

pub trait Outside {
    /// GitHub's answer to a GET of the API path, of at most `max` bytes.
    fn github(&self, path: &str, accept: &str, max: u64) -> Result<Vec<u8>, Failure>;

    /// The verified evidence that `builder` made this file from `commit` of
    /// `repository` (`owner/name`).
    fn provenance(
        &self,
        package: &Path,
        repository: &str,
        commit: &str,
        builder: &str,
    ) -> Result<Provenance, String>;

    /// The JSON report of `cargo audit` on this lock file.
    fn audit(&self, lockfile: &Path) -> Result<Vec<u8>, String>;
}

/// The real services, through the trusted programs `gh` and `cargo-audit`
/// on PATH.
#[derive(Debug)]
pub struct Live;

const MAX_AUDIT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ERROR_BYTES: u64 = 4096;

impl Outside for Live {
    fn github(&self, path: &str, accept: &str, max: u64) -> Result<Vec<u8>, Failure> {
        let mut gh = Command::new("gh");
        gh.args(["api", "--hostname", "github.com", "--method", "GET"])
            .args(["--header", &format!("Accept: {accept}"), path])
            .env("GH_PROMPT_DISABLED", "1");
        let (ok, answer, errors) = run(gh, max).map_err(Failure::NotRun)?;
        if ok {
            Ok(answer)
        } else if errors.contains("(HTTP 404)") {
            Err(Failure::Missing)
        } else {
            Err(Failure::NotRun(format!("gh: {}", errors.trim())))
        }
    }

    fn provenance(
        &self,
        package: &Path,
        repository: &str,
        commit: &str,
        builder: &str,
    ) -> Result<Provenance, String> {
        verify_package(package, &Expected::new(repository, commit, builder)?)
    }

    fn audit(&self, lockfile: &Path) -> Result<Vec<u8>, String> {
        let mut audit = Command::new("cargo-audit");
        audit.args(["audit", "--json", "--file"]).arg(lockfile);
        // It reads `.cargo/audit.toml` where it runs, and needs no token.
        if let Some(dir) = lockfile.parent() {
            audit.current_dir(dir);
        }
        for token in ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN"] {
            audit.env_remove(token);
        }
        // It also fails when it finds something; its report tells.
        let (_, report, errors) = run(audit, MAX_AUDIT_BYTES)?;
        if report.is_empty() {
            return Err(format!("cargo-audit: {}", errors.trim()));
        }
        Ok(report)
    }
}

/// Runs a program and returns whether it succeeded, its output and the
/// start of its errors. More output than `max` is an error.
fn run(mut command: Command, max: u64) -> Result<(bool, Vec<u8>, String), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {name}: {e}"))?;
    let errors = child.stderr.take().map(|mut stderr| {
        std::thread::spawn(move || {
            let mut start = Vec::new();
            let _ = (&mut stderr).take(MAX_ERROR_BYTES).read_to_end(&mut start);
            // Keep reading, or the program would wait for us.
            let _ = io::copy(&mut stderr, &mut io::sink());
            String::from_utf8_lossy(&start).into_owned()
        })
    });
    let mut output = Vec::new();
    let read = child
        .stdout
        .take()
        .map(|out| out.take(max.saturating_add(1)).read_to_end(&mut output));
    let too_long = output.len() as u64 > max;
    if too_long || !matches!(read, Some(Ok(_))) {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| format!("{name}: {e}"))?;
    if too_long {
        return Err(format!("{name}: the answer is larger than {max} bytes"));
    }
    if let Some(Err(e)) = read {
        return Err(format!("{name}: {e}"));
    }
    let errors = errors.and_then(|e| e.join().ok()).unwrap_or_default();
    Ok((status.success(), output, errors))
}
