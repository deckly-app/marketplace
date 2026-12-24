//! What is inside a submitted package. The archive is only read, in memory:
//! nothing is unpacked to disk and nothing in it is started.

use deckly_plugin_protocol::limits::{MAX_MANIFEST_BYTES, MAX_PATH_BYTES};
use deckly_plugin_protocol::{MANIFEST_FILE, Manifest};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

/// All files of a package together, unpacked.
pub const MAX_EXPANDED_BYTES: u64 = 300_000_000;
/// Deckly's own bounds for installing.
const MAX_FILES: usize = 50_000;
const MAX_DEPTH: usize = 32;
/// Enough of a file to see which system a program is for.
const HEAD_BYTES: usize = 4096;
/// Problems with names; the rest of a bad archive adds nothing.
const MAX_PROBLEMS: usize = 20;

#[derive(Debug)]
pub struct Contents {
    pub manifest: Manifest,
    /// Path inside the plugin folder to the file.
    pub files: BTreeMap<String, Item>,
    pub expanded: u64,
}

#[derive(Debug)]
pub struct Item {
    pub head: Vec<u8>,
    pub executable: bool,
    pub empty: bool,
}

/// One entry of the archive's own list.
struct Entry {
    name: String,
    dir: bool,
    size: u64,
    executable: bool,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let (value, _) = bytes.get(at..)?.split_first_chunk()?;
    Some(u16::from_le_bytes(*value))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let (value, _) = bytes.get(at..)?.split_first_chunk()?;
    Some(u32::from_le_bytes(*value))
}

/// Reads the package of plugin `id`, or says what is wrong with it.
pub fn read(bytes: &[u8], id: &str) -> Result<Contents, Vec<String>> {
    let entries = list(bytes).map_err(|e| vec![e])?;
    let problems = check_names(&entries, id);
    if !problems.is_empty() {
        return Err(problems);
    }
    let declared: u64 = entries.iter().map(|e| e.size).sum();
    if declared > MAX_EXPANDED_BYTES {
        return Err(vec![too_large()]);
    }
    unpack(bytes, id, &entries).map_err(|e| vec![e])
}

fn too_large() -> String {
    format!("it is larger than {MAX_EXPANDED_BYTES} bytes when unpacked")
}

/// Reads the list of entries at the end of the archive. A zip library drops
/// repeated names without a word, and tolerates data around the archive;
/// here each entry counts and the list must end the file.
fn list(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    const END: usize = 22;
    let bad = || "it is not a plain zip archive".to_owned();
    let end_at = bytes.len().checked_sub(END).ok_or_else(bad)?;
    let end = bytes.get(end_at..).ok_or_else(bad)?;
    let field = |at| u16_at(end, at).ok_or_else(bad);
    let (count, size, start) = (field(10)?, u32_at(end, 12), u32_at(end, 16));
    let (size, start) = (size.ok_or_else(bad)?, start.ok_or_else(bad)?);
    // One part, no comment, no zip64: a package within the limits needs none.
    let plain = end.starts_with(b"PK\x05\x06")
        && field(4)? == 0
        && field(6)? == 0
        && field(8)? == count
        && field(20)? == 0
        && count != u16::MAX
        && u64::from(start) + u64::from(size) == end_at as u64;
    if !plain {
        return Err(bad());
    }
    if usize::from(count) > MAX_FILES {
        return Err(format!("it has more than {MAX_FILES} files"));
    }
    let mut rest = bytes.get(start as usize..end_at).ok_or_else(bad)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let (header, after) = rest.split_at_checked(46).ok_or_else(bad)?;
        if !header.starts_with(b"PK\x01\x02") {
            return Err(bad());
        }
        let short = |at| u16_at(header, at).map(usize::from).ok_or_else(bad);
        let long = |at| u32_at(header, at).ok_or_else(bad);
        let (name, after) = after.split_at_checked(short(28)?).ok_or_else(bad)?;
        rest = after.get(short(30)? + short(32)?..).ok_or_else(bad)?;
        let name = std::str::from_utf8(name)
            .map_err(|_| "an entry's name is not valid UTF-8".to_owned())?;
        let shown = || format!("{name:.200?}");
        let (flags, method, size) = (short(8)?, short(10)?, long(24)?);
        if flags & 1 != 0 {
            return Err(format!("{} is encrypted", shown()));
        }
        if !matches!(method, 0 | 8) {
            return Err(format!("{} has an unusual compression", shown()));
        }
        if size == u32::MAX || long(20)? == u32::MAX || long(42)? == u32::MAX {
            return Err(bad());
        }
        let mode = long(38)? >> 16;
        let dir = name.ends_with('/');
        match mode & 0o170_000 {
            0 => {}
            0o100_000 if !dir => {}
            0o040_000 if dir => {}
            0o120_000 => return Err(format!("{} is a link", shown())),
            _ => return Err(format!("{} is not a plain file or folder", shown())),
        }
        if dir && size != 0 {
            return Err(format!("the folder {} has content", shown()));
        }
        entries.push(Entry {
            name: name.to_owned(),
            dir,
            size: size.into(),
            executable: mode & 0o111 != 0,
        });
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(entries)
}

/// Why a path cannot be unpacked safely and alike on every system.
fn path_problem(path: &str) -> Option<&'static str> {
    if path.len() > MAX_PATH_BYTES {
        return Some("is too long");
    }
    if path.split('/').count() > MAX_DEPTH {
        return Some("is nested too deep");
    }
    if path.contains(|c: char| c.is_control() || r#"\:*?"<>|"#.contains(c)) {
        return Some("has a character that Windows does not allow");
    }
    path.split('/').find_map(|part| {
        let stem = part.split('.').next().unwrap_or_default().trim_end();
        let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .iter()
            .any(|d| stem.eq_ignore_ascii_case(d))
            || matches!(
                stem.to_ascii_uppercase().as_bytes(),
                [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
            );
        if part.is_empty() || part == "." || part == ".." {
            Some("leaves the plugin folder or has an empty part")
        } else if part.ends_with(['.', ' ']) || device {
            Some("is a name that Windows changes or reserves")
        } else {
            None
        }
    })
}

fn check_names(entries: &[Entry], id: &str) -> Vec<String> {
    let mut problems = Vec::new();
    // Lowercase path to the path as written, and whether it is a folder.
    let mut seen: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    for entry in entries {
        if problems.len() >= MAX_PROBLEMS {
            break;
        }
        let name = &entry.name;
        let path = name.strip_suffix('/').unwrap_or(name);
        if let Some(problem) = path_problem(path) {
            problems.push(format!("the path {name:.200?} {problem}"));
            continue;
        }
        if path.split('/').next() != Some(id) || (path == id && !entry.dir) {
            problems.push(format!("{name:.200?} is outside the plugin folder {id}"));
            continue;
        }
        let parents = path.match_indices('/').filter_map(|(at, _)| path.get(..at));
        for (part, dir) in parents
            .map(|p| (p, true))
            .chain(std::iter::once((path, entry.dir)))
        {
            let Some((other, other_dir)) = seen.insert(part.to_lowercase(), (part, dir)) else {
                continue;
            };
            if other != part {
                problems.push(format!(
                    "{part:.200?} and {other:.200?} differ only in case"
                ));
            } else if !(dir && other_dir) {
                problems.push(format!("{part:.200?} is in the archive twice"));
            } else {
                continue;
            }
            break;
        }
    }
    problems
}

fn unpack(bytes: &[u8], id: &str, entries: &[Entry]) -> Result<Contents, String> {
    let unreadable = |e: &dyn std::fmt::Display| format!("it cannot be unpacked: {e:.200}");
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| unreadable(&e))?;
    if zip.len() != entries.len() {
        return Err("programs would read its list of files differently".into());
    }
    let mut files = BTreeMap::new();
    let mut manifest = None;
    let mut expanded = 0u64;
    let mut buffer = vec![0; 64 * 1024];
    for (at, entry) in entries.iter().enumerate() {
        let mut file = zip.by_index(at).map_err(|e| unreadable(&e))?;
        // An extra field can give an entry a second name.
        if file.name().map_err(|e| unreadable(&e))? != entry.name.as_str() {
            return Err(format!("{:.200?} has a second name", entry.name));
        }
        if entry.dir {
            continue;
        }
        let path = entry
            .name
            .strip_prefix(id)
            .and_then(|p| p.strip_prefix('/'))
            .ok_or("a file is outside the plugin folder")?;
        let is_manifest = path == MANIFEST_FILE;
        let keep = if is_manifest {
            MAX_MANIFEST_BYTES + 1
        } else {
            HEAD_BYTES
        };
        let mut head = Vec::new();
        // Count what really comes out: the sizes in the list are claims.
        // Reading to the end also checks the CRC.
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|e| format!("{path:.200?} cannot be unpacked: {e:.200}"))?;
            let Some(part) = buffer.get(..read).filter(|p| !p.is_empty()) else {
                break;
            };
            expanded += part.len() as u64;
            if expanded > MAX_EXPANDED_BYTES {
                return Err(too_large());
            }
            let missing = keep.saturating_sub(head.len()).min(part.len());
            head.extend_from_slice(part.get(..missing).unwrap_or_default());
        }
        if is_manifest {
            manifest = Some(Manifest::parse(&head)?);
        }
        files.insert(
            path.to_owned(),
            Item {
                empty: head.is_empty(),
                head,
                executable: entry.executable,
            },
        );
    }
    Ok(Contents {
        manifest: manifest.ok_or_else(|| format!("it has no {id}/{MANIFEST_FILE}"))?,
        files,
        expanded,
    })
}

/// Whether a file starts like something an operating system runs.
pub fn looks_executable(head: &[u8]) -> bool {
    [
        &b"\x7fELF"[..],
        b"MZ",
        b"#!",
        b"\xcf\xfa\xed\xfe",
        b"\xce\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ]
    .iter()
    .any(|magic| head.starts_with(magic))
}

/// Whether a file starts like a 64-bit program for `target`.
pub fn runs_on(head: &[u8], target: &str) -> bool {
    let arm = target.starts_with("aarch64-");
    if target.contains("-linux-") {
        let machine = if arm { 183 } else { 62 };
        head.starts_with(b"\x7fELF\x02\x01") && u16_at(head, 18) == Some(machine)
    } else if target.contains("-windows-") {
        let machine = if arm { 0xaa64 } else { 0x8664 };
        let header = u32_at(head, 0x3c).and_then(|at| head.get(at as usize..));
        head.starts_with(b"MZ")
            && header.is_some_and(|h| h.starts_with(b"PE\0\0") && u16_at(h, 4) == Some(machine))
    } else {
        let cpu: u32 = if arm { 0x0100_000c } else { 0x0100_0007 };
        if head.starts_with(b"\xcf\xfa\xed\xfe") {
            return u32_at(head, 4) == Some(cpu);
        }
        // Several processors in one file: a list of 20-byte records.
        head.strip_prefix(b"\xca\xfe\xba\xbe")
            .and_then(|rest| rest.split_first_chunk::<4>())
            .is_some_and(|(count, list)| {
                list.as_chunks::<20>()
                    .0
                    .iter()
                    .take(u32::from_be_bytes(*count) as usize)
                    .any(|record| record.starts_with(&cpu.to_be_bytes()))
            })
    }
}
