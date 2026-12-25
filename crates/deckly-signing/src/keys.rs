//! Private keys and their public halves.
//!
//! An error or output never has any part of a private key or passphrase, and
//! no type here that holds one can be printed.

use crate::ENVIRONMENT;
use crate::files;
use aws_lc_rs::signature::Ed25519KeyPair;
use pkcs8::der::pem::PemLabel;
use pkcs8::pkcs5::{pbes2, scrypt};
use pkcs8::{EncryptedPrivateKeyInfo, LineEnding, PrivateKeyInfo, SecretDocument};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tough::key_source::KeySource;
use tough::schema::key::Key as PublicKey;
use tough::sign::Sign;
use zeroize::Zeroizing;

/// The secret of the publishing job.
pub const SIGNER_VARIABLE: &str = "DECKLY_SIGNING_KEY";
/// The shortest passphrase for the offline key, in characters.
pub const MIN_PASSPHRASE: usize = 16;

const MAX_KEY_BYTES: u64 = 16 * 1024;

/// What a key is for. It is in the first line of a key file, so that one is
/// never taken for the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Signs roots and targets documents. Always encrypted.
    Offline,
    /// The publishing job's key.
    Signer,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Signer => "signer",
        }
    }

    fn header(self) -> String {
        format!(
            "Deckly Marketplace {ENVIRONMENT} {} key. Secret.",
            self.name()
        )
    }

    fn label(self) -> &'static str {
        match self {
            Self::Offline => EncryptedPrivateKeyInfo::PEM_LABEL,
            Self::Signer => PrivateKeyInfo::PEM_LABEL,
        }
    }
}

/// A private key in memory.
#[derive(Clone)]
pub struct PrivateKey(Arc<Ed25519KeyPair>);

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("PrivateKey")
    }
}

type SignError = Box<dyn std::error::Error + Send + Sync>;

#[tough::async_trait]
impl Sign for PrivateKey {
    fn tuf_key(&self) -> PublicKey {
        self.0.tuf_key()
    }

    async fn sign(
        &self,
        message: &[u8],
        _: &(dyn aws_lc_rs::rand::SecureRandom + Sync),
    ) -> Result<Vec<u8>, SignError> {
        Ok(self.0.try_sign(message)?.as_ref().to_vec())
    }
}

#[tough::async_trait]
impl KeySource for PrivateKey {
    async fn as_sign(&self) -> Result<Box<dyn Sign>, SignError> {
        Ok(Box::new(self.clone()))
    }

    async fn write(&self, _: &str, _: &str) -> Result<(), SignError> {
        Err("keys are only written by keys::create".into())
    }
}

/// The public half, as `<key-file>.pub` has it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicHalf {
    environment: String,
    kind: Kind,
    key: PublicKey,
}

pub fn key_id(key: &PublicKey) -> Result<String, String> {
    let id = key.key_id().map_err(|e| e.to_string())?;
    Ok(id.iter().map(|b| format!("{b:02x}")).collect())
}

/// Reads the public half of a signer's key.
pub fn read_public_signer(path: &Path) -> Result<PublicKey, String> {
    let fail = |e: &str| format!("{}: {e}", path.display());
    let bytes = files::required(path, MAX_KEY_BYTES)?;
    let half: PublicHalf = serde_json::from_slice(&bytes)
        .map_err(|_| fail("is not the .pub file of a key that this tool made"))?;
    if half.environment != ENVIRONMENT {
        return Err(fail(&format!("is not a {ENVIRONMENT} key")));
    }
    if half.kind != Kind::Signer {
        return Err(fail("is not a signer's key"));
    }
    if !matches!(half.key, PublicKey::Ed25519 { .. }) {
        return Err(fail("is not an Ed25519 key"));
    }
    Ok(half.key)
}

/// Makes a key: the private half in the new file `path`, which only its
/// owner can read, and the public half in `<path>.pub`. Returns the public
/// half's file and the key's ID.
pub fn create(
    kind: Kind,
    path: &Path,
    passphrase: Option<&str>,
) -> Result<(PathBuf, String), String> {
    refuse_checkout(path)?;
    let mut public = path.as_os_str().to_owned();
    public.push(".pub");
    let public = PathBuf::from(public);
    // Found out before there is a key without its public half. Creating the
    // files refuses existing ones again.
    for path in [path, &public] {
        if fs::symlink_metadata(path).is_ok() {
            return Err(format!("{} already exists", path.display()));
        }
    }
    let failed = |_| "no key could be made".to_string();
    let pair = Ed25519KeyPair::generate().map_err(failed)?;
    let document = pair.to_pkcs8v1().map_err(failed)?;
    let info = PrivateKeyInfo::try_from(document.as_ref()).map_err(|e| e.to_string())?;
    let document = match (kind, passphrase) {
        (Kind::Signer, None) => SecretDocument::encode_msg(&info).map_err(|e| e.to_string())?,
        (Kind::Offline, Some(passphrase)) => encrypt(&info, passphrase)?,
        (Kind::Offline, None) => return Err("the offline key needs a passphrase".into()),
        (Kind::Signer, Some(_)) => return Err("the signer's key has no passphrase".into()),
    };
    let pem = document
        .to_pem(kind.label(), LineEnding::LF)
        .map_err(|e| e.to_string())?;
    let text = Zeroizing::new(format!("{}\n{}", kind.header(), pem.as_str()));

    let key = PrivateKey(Arc::new(pair));
    let id = key_id(&key.tuf_key())?;
    let half = PublicHalf {
        environment: ENVIRONMENT.into(),
        kind,
        key: key.tuf_key(),
    };
    let mut half = serde_json::to_vec_pretty(&half).map_err(|e| e.to_string())?;
    half.push(b'\n');
    create_private(path, text.as_bytes())?;
    if let Err(e) = files::create_all(&[(public.clone(), half)]) {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok((public, id))
}

fn encrypt(info: &PrivateKeyInfo, passphrase: &str) -> Result<SecretDocument, String> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!(
            "the passphrase needs at least {MIN_PASSPHRASE} characters"
        ));
    }
    let (mut salt, mut iv) = ([0; 16], [0; 16]);
    for random in [&mut salt, &mut iv] {
        aws_lc_rs::rand::fill(random).map_err(|_| "no random numbers")?;
    }
    // scrypt with N = 2^17, r = 8, p = 1: 128 MiB for each guess.
    let cost = scrypt::Params::new(17, 8, 1, 32).map_err(|e| e.to_string())?;
    pbes2::Parameters::scrypt_aes256cbc(cost, &salt, &iv)
        .map_err(|e| e.to_string())
        .and_then(|p| {
            info.encrypt_with_params(p, passphrase)
                .map_err(|e| e.to_string())
        })
}

/// Reads the offline key. `passphrase` is asked for once the file is known to
/// be one.
pub fn read_offline(
    path: &Path,
    passphrase: impl FnOnce() -> Result<Zeroizing<String>, String>,
) -> Result<PrivateKey, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    let text = read_private(path)?;
    let document = parse(Kind::Offline, &text).map_err(fail)?;
    let encrypted = EncryptedPrivateKeyInfo::try_from(document.as_bytes())
        .map_err(|_| fail("is damaged".into()))?;
    let passphrase = passphrase()?;
    let document = encrypted
        .decrypt(passphrase.as_str())
        .map_err(|_| fail("the passphrase is wrong, or the file is damaged".into()))?;
    pair(document.as_bytes()).map_err(fail)
}

/// The signer's key from its file or, if there is none, from the environment
/// variable [`SIGNER_VARIABLE`].
pub fn read_signer(path: Option<&Path>) -> Result<PrivateKey, String> {
    let (text, from) = match path {
        Some(path) => (read_private(path)?, path.display().to_string()),
        None => {
            let text = std::env::var(SIGNER_VARIABLE).unwrap_or_default();
            (Zeroizing::new(text), SIGNER_VARIABLE.to_string())
        }
    };
    if text.trim().is_empty() {
        return Err(format!(
            "{from} is empty: there is no key to sign with. See docs/owner-setup.md"
        ));
    }
    parse(Kind::Signer, &text)
        .and_then(|document| pair(document.as_bytes()))
        .map_err(|e| format!("{from}: {e}"))
}

fn pair(document: &[u8]) -> Result<PrivateKey, String> {
    let pair = Ed25519KeyPair::from_pkcs8(document).map_err(|_| "is not an Ed25519 key")?;
    Ok(PrivateKey(Arc::new(pair)))
}

/// Takes a key file apart, if it is for this kind and environment.
fn parse(kind: Kind, text: &str) -> Result<SecretDocument, String> {
    let wrong = || format!("is not a {ENVIRONMENT} {} key of this tool", kind.name());
    let (header, pem) = text.trim().split_once('\n').ok_or_else(wrong)?;
    if header.trim_end() != kind.header() {
        return Err(wrong());
    }
    match SecretDocument::from_pem(pem.trim_start()) {
        Ok((label, document)) if label == kind.label() => Ok(document),
        _ => Err("is damaged".into()),
    }
}

/// Asks for a passphrase: at the terminal without showing it, or else as the
/// next line of the input, for a password manager. A new one is asked for
/// twice at the terminal.
pub fn ask_passphrase(what: &str, new: bool) -> Result<Zeroizing<String>, String> {
    let fail = |e: std::io::Error| format!("no passphrase: {e}");
    if !std::io::stdin().is_terminal() {
        let mut line = Zeroizing::new(String::new());
        std::io::stdin().read_line(&mut line).map_err(fail)?;
        return Ok(Zeroizing::new(
            line.trim_end_matches(['\r', '\n']).to_string(),
        ));
    }
    let ask = |prompt: String| {
        rpassword::prompt_password(prompt)
            .map(Zeroizing::new)
            .map_err(fail)
    };
    let passphrase = ask(format!("Passphrase for {what}: "))?;
    if new && ask("The same again: ".into())? != passphrase {
        return Err("the two passphrases are not the same".into());
    }
    Ok(passphrase)
}

/// Refuses a place in a git checkout or repository, from where a key could
/// be committed or served.
fn refuse_checkout(path: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let parent = match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    };
    // Without links, which could lead into one.
    let parent = fs::canonicalize(parent).map_err(fail)?;
    for dir in parent.ancestors() {
        let bare = dir.join("HEAD").is_file() && dir.join("objects").is_dir();
        let checkout = match fs::symlink_metadata(dir.join(".git")) {
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(e) => return Err(fail(e)),
            Ok(_) => true,
        };
        if bare || checkout {
            return Err(format!(
                "{} is inside the git repository {}; keep private keys out of it",
                path.display(),
                dir.display()
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn create_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    // Fails when anything is there, also a link. The mode is set as the file
    // is created, so there is no moment when others can open it.
    let mut file = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(fail)?;
    // Some drives, such as most USB sticks, know no owners and ignore it.
    let private = file.metadata().map(|m| m.permissions().mode() & 0o077 == 0);
    let written = match private {
        Ok(true) => file.write_all(bytes).and_then(|()| file.sync_all()),
        Ok(false) => Err(std::io::Error::other(
            "this drive cannot keep the file from other users",
        )),
        Err(e) => Err(e),
    };
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written.map_err(fail)
}

/// Windows needs unsafe code to limit who can read a file, and this
/// repository has none.
#[cfg(not(unix))]
fn create_private(_: &Path, _: &[u8]) -> Result<(), String> {
    Err("keys can only be made on Linux and macOS: here the file could not be kept private".into())
}

/// A key file, if nobody else can read it and git cannot either.
fn read_private(path: &Path) -> Result<Zeroizing<String>, String> {
    refuse_checkout(path)?;
    let bytes = Zeroizing::new(files::required(path, MAX_KEY_BYTES)?);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(format!(
                "{0}: others can read it. Run `chmod 600 {0}`, and replace the key if somebody may have",
                path.display()
            ));
        }
    }
    let text =
        std::str::from_utf8(&bytes).map_err(|_| format!("{}: is not text", path.display()))?;
    Ok(Zeroizing::new(text.to_string()))
}
