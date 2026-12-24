//! `deckly-registry`: checks the registry and submissions to it, generates
//! the catalog and puts it with its signed documents on a host.

use deckly_registry::publish::{Publication, read_signed};
use deckly_registry::{Authorization, load, submission, write};
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: deckly-registry validate <registry>
       deckly-registry generate <registry> <new-folder> [--previous <catalog.json>]
       deckly-registry publish <generated-folder> <signed-folder> <site-folder>
       deckly-registry check <registry> <submitted-registry> <report-folder> --submitter <GitHub account number>
       deckly-registry check <registry> <submitted-registry> <report-folder> --pull-request <owner/registry> <number>
       deckly-registry approve <registry> <submitted-registry> <new-folder> --pull-request <owner/registry> <number> \
         --head <commit> --candidate <SHA-256> --run <number> --authorization <kind>
kinds: \"independent review\" or \"owner authorization, no independent review\"";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [command, registry] if command == "validate" => load(Path::new(registry)).map(|s| {
            println!(
                "valid: {} plugins, {} approved releases",
                s.plugins, s.releases
            );
        }),
        [command, registry, out] if command == "generate" => generate(registry, out, None),
        [command, registry, out, option, previous]
            if command == "generate" && option == "--previous" =>
        {
            generate(registry, out, Some(previous))
        }
        [command, generated, signed, site] if command == "publish" => {
            publish(generated, signed, site)
        }
        [command, registry, submitted, out, option, submitter]
            if command == "check" && option == "--submitter" =>
        {
            let Some(submitter) = number(submitter) else {
                return usage();
            };
            let report = submission::check(
                Path::new(registry),
                Path::new(submitted),
                submitter,
                &submission::Live,
            );
            finish(report, out)
        }
        [
            command,
            registry,
            submitted,
            out,
            option,
            repository,
            pull_request,
        ] if command == "check" && option == "--pull-request" => {
            let (Some(repository), Some(pull_request)) =
                (repository.to_str(), number(pull_request))
            else {
                return usage();
            };
            let report = submission::check_pull(
                Path::new(registry),
                Path::new(submitted),
                repository,
                pull_request,
                &submission::Live,
            );
            finish(report, out)
        }
        [command, registry, submitted, out, options @ ..] if command == "approve" => {
            let Some(request) = request(options) else {
                return usage();
            };
            approve(registry, submitted, out, &request)
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problems) => {
            for problem in problems {
                // Records are untrusted: no line breaks or terminal codes.
                eprintln!("error: {}", problem.replace(char::is_control, "?"));
            }
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn number(text: &OsString) -> Option<u64> {
    text.to_str()?.parse().ok()
}

/// The options of `approve`, all of them and in this order.
fn request(options: &[OsString]) -> Option<submission::Request> {
    let options: Vec<_> = options.iter().map(|o| o.to_str()).collect::<Option<_>>()?;
    let &[
        "--pull-request",
        repository,
        pull_request,
        "--head",
        head,
        "--candidate",
        candidate,
        "--run",
        run,
        "--authorization",
        authorization,
    ] = options.as_slice()
    else {
        return None;
    };
    Some(submission::Request {
        repository: repository.into(),
        pull_request: pull_request.parse().ok()?,
        head: head.into(),
        candidate: candidate.into(),
        run: run.parse().ok()?,
        authorization: Authorization::parse(authorization)?,
    })
}

fn approve(
    registry: &OsString,
    submitted: &OsString,
    out: &OsString,
    request: &submission::Request,
) -> Result<(), Vec<String>> {
    let approved = submission::approve(
        Path::new(registry),
        Path::new(submitted),
        request,
        &submission::Live,
    )?;
    submission::write_approved(&approved, Path::new(out)).map_err(|e| vec![e])?;
    print!("{}", approved.message);
    Ok(())
}

fn generate(
    registry: &OsString,
    out: &OsString,
    previous: Option<&OsString>,
) -> Result<(), Vec<String>> {
    let snapshot = load(Path::new(registry))?;
    if let Some(previous) = previous {
        snapshot.check_follows(Path::new(previous))?;
    }
    write(&snapshot, Path::new(out)).map_err(|e| vec![e])
}

fn publish(generated: &OsString, signed: &OsString, site: &OsString) -> Result<(), Vec<String>> {
    let signed = read_signed(Path::new(signed)).map_err(|e| vec![e])?;
    let site = Path::new(site);
    let publication = Publication::prepare(Path::new(generated), &signed, site)?;
    let count = publication.uploads().len();
    publication.finish().map_err(|e| vec![e])?;
    println!("published: {count} new files");
    Ok(())
}

/// Writes the report, and fails when it has blockers.
fn finish(report: Result<submission::Report, String>, out: &OsString) -> Result<(), Vec<String>> {
    let report = report.map_err(|e| vec![e])?;
    submission::write(&report, Path::new(out)).map_err(|e| vec![e])?;
    let blockers = &report.blockers;
    if blockers.count > 0 {
        let mut problems: Vec<_> = blockers.first.iter().map(|b| b.text.clone()).collect();
        problems.push(format!("{} blockers", blockers.count));
        return Err(problems);
    }
    println!("no blockers, {} warnings", report.warnings.count);
    Ok(())
}
