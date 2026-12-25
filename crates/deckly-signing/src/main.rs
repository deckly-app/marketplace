//! `deckly-sign`: the maintainers' tool for keys, signatures and checking a
//! host. See `docs/owner-setup.md`.

use deckly_signing::host::{self, Expected, Site};
use deckly_signing::keys::{self, Kind, ask_passphrase};
use deckly_signing::offline::{self, Offline};
use deckly_signing::{ENVIRONMENT, publication};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage: deckly-sign <command>
Makes keys, on a computer that you trust:
  deckly-sign new-offline-key <new-file>
  deckly-sign new-signer-key <new-file>
Signs with the offline key. <trust> is the folder with all roots:
  deckly-sign first-root <trust> --key <offline-key> --signer <signer-key.pub> --days <n>
  deckly-sign next-root <trust> --key <offline-key> [--new-key <offline-key>] [--signer <signer-key.pub>] --days <n>
  deckly-sign check <trust> [--pinned]
Signs and checks a publication, in the publishing job:
  deckly-sign current <site> <new-folder>
  deckly-sign sign <generated> <trust> <site> <new-folder> --days <n> [--first] [--key <signer-key>]
  deckly-sign verify <trust> <site-folder or https address> [--before <site>] [--deployed <site>] [--wait <minutes>]
Without --key, `sign` takes the key from the variable DECKLY_SIGNING_KEY.
Passphrases are asked for, or read from the input line by line.";

/// Options without a value.
const FLAGS: [&str; 2] = ["--first", "--pinned"];
/// Options with one.
const OPTIONS: [&str; 7] = [
    "--before",
    "--days",
    "--deployed",
    "--key",
    "--new-key",
    "--signer",
    "--wait",
];

struct Arguments {
    values: Vec<OsString>,
    options: BTreeMap<String, OsString>,
}

/// A mistake in the command, or something that went wrong.
enum Problem {
    Usage(String),
    Failed(String),
}

impl From<String> for Problem {
    fn from(problem: String) -> Self {
        Self::Failed(problem)
    }
}

impl Arguments {
    fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, Problem> {
        let (mut values, mut options) = (Vec::new(), BTreeMap::new());
        let mut args = args;
        while let Some(arg) = args.next() {
            let Some(name) = arg.to_str().filter(|a| a.starts_with("--")) else {
                values.push(arg);
                continue;
            };
            // Not shown: it could be anything.
            if !FLAGS.contains(&name) && !OPTIONS.contains(&name) {
                return Err(Problem::Usage("an option is not known".into()));
            }
            let value = if FLAGS.contains(&name) {
                OsString::new()
            } else {
                let value = args.next();
                value.ok_or_else(|| Problem::Usage(format!("{name} needs a value")))?
            };
            if options.insert(name.to_string(), value).is_some() {
                return Err(Problem::Usage(format!("{name} is there twice")));
            }
        }
        Ok(Self { values, options })
    }

    fn take(&mut self, name: &str) -> Option<OsString> {
        self.options.remove(name)
    }

    fn path(&mut self, name: &str) -> Option<PathBuf> {
        self.take(name).map(PathBuf::from)
    }

    fn required(&mut self, name: &str) -> Result<PathBuf, Problem> {
        self.path(name)
            .ok_or_else(|| Problem::Usage(format!("{name} is missing")))
    }

    fn number(&mut self, name: &str) -> Result<Option<u16>, Problem> {
        let Some(value) = self.take(name) else {
            return Ok(None);
        };
        let number = value.to_str().and_then(|v| v.parse().ok());
        number
            .map(Some)
            .ok_or_else(|| Problem::Usage(format!("{name} needs a number")))
    }

    fn days(&mut self) -> Result<u16, Problem> {
        self.number("--days")?
            .ok_or_else(|| Problem::Usage("--days is missing".into()))
    }

    /// An option that a command does not know must not be ignored.
    fn done(&self) -> Result<(), Problem> {
        match self.options.keys().next() {
            Some(name) => Err(Problem::Usage(format!("{name} is not known here"))),
            None => Ok(()),
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(Problem::Usage(problem)) => {
            eprintln!("error: {}\n{USAGE}", problem.replace(char::is_control, "?"));
            ExitCode::from(2)
        }
        Err(Problem::Failed(problem)) => {
            eprintln!("error: {}", problem.replace(char::is_control, "?"));
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<String, Problem> {
    let mut args = std::env::args_os().skip(1);
    // Errors show paths, and a key in the place of one must not get into a log.
    if std::env::args_os().any(|a| a.to_string_lossy().contains("PRIVATE KEY")) {
        let problem = "a key never goes on the command line. Others may have seen it: replace it";
        return Err(Problem::Failed(problem.into()));
    }
    let command = args.next().unwrap_or_default();
    let command = command.to_string_lossy().into_owned();
    let mut args = Arguments::parse(args)?;
    let values = std::mem::take(&mut args.values);
    let values: Vec<&Path> = values.iter().map(Path::new).collect();
    match (command.as_str(), values.as_slice()) {
        ("new-offline-key", [file]) => {
            args.done()?;
            let passphrase = ask_passphrase("the new offline key", true)?;
            made(keys::create(Kind::Offline, file, Some(&passphrase))?)
        }
        ("new-signer-key", [file]) => {
            args.done()?;
            made(keys::create(Kind::Signer, file, None)?)
        }
        ("first-root", [trust]) => {
            let (key, signer) = (args.required("--key")?, args.required("--signer")?);
            let days = args.days()?;
            args.done()?;
            let signer = keys::read_public_signer(&signer)?;
            let key = keys::read_offline(&key, || ask_passphrase("the offline key", false))?;
            Ok(offline::first(trust, &key, &signer, days)?.summary()?)
        }
        ("next-root", [trust]) => {
            let (key, new_key) = (args.required("--key")?, args.path("--new-key"));
            let signer = args.path("--signer");
            let days = args.days()?;
            args.done()?;
            let signer = signer.map(|s| keys::read_public_signer(&s)).transpose()?;
            let key = keys::read_offline(&key, || ask_passphrase("the offline key", false))?;
            let new_key = new_key
                .map(|new| {
                    keys::read_offline(&new, || ask_passphrase("the new offline key", false))
                })
                .transpose()?;
            let signed = offline::next(trust, &key, new_key.as_ref(), signer.as_ref(), days)?;
            Ok(signed.summary()?)
        }
        ("check", [trust]) => {
            let pinned = args.take("--pinned").is_some();
            args.done()?;
            let offline = Offline::read(trust)?;
            if pinned {
                offline.check_pinned()?;
            }
            Ok(offline.summary()?)
        }
        ("current", [site, out]) => {
            args.done()?;
            publication::current(site, out)?;
            Ok(String::new())
        }
        ("sign", [generated, trust, site, out]) => {
            let days = args.days()?;
            let first = args.take("--first").is_some();
            let key = args.path("--key");
            args.done()?;
            let offline = Offline::read(trust)?;
            let key = keys::read_signer(key.as_deref())?;
            let signed =
                publication::sign_publication(generated, &offline, site, out, &key, days, first)?;
            Ok(format!(
                "signed for {ENVIRONMENT}: generation {}, version {}, current until {}\n",
                signed.generation, signed.version, signed.expires
            ))
        }
        ("verify", [trust, site]) => {
            let minutes = args.number("--wait")?.unwrap_or(0);
            let expected = Expected {
                before: args.path("--before"),
                deployed: args.path("--deployed"),
                wait: Duration::from_secs(u64::from(minutes) * 60),
            };
            args.done()?;
            let site = Site::parse(site.as_os_str())?;
            Ok(host::verify(&Offline::read(trust)?, &site, &expected)?)
        }
        _ => Err(Problem::Usage("no such command".into())),
    }
}

fn made((public, id): (PathBuf, String)) -> Result<String, Problem> {
    Ok(format!(
        "key ID: {id}\nThe public half is in {}\n",
        public.display()
    ))
}
