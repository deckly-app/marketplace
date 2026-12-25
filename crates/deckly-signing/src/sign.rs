//! Signing one document with `tough`.

use crate::keys::PrivateKey;
use aws_lc_rs::rand::SystemRandom;
use deckly_catalog::sha256;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::HashMap;
use std::num::NonZeroU64;
use tough::editor::signed::SignedRole;
use tough::key_source::KeySource;
use tough::schema::decoded::{Decoded, Hex};
use tough::schema::{Hashes, KeyHolder, Metafile, Role, Signed};

pub const SPEC: &str = "1.0.0";
pub const CATALOG_ROLE: &str = "catalog-publisher";
pub const REVOCATIONS_ROLE: &str = "revocations";

/// `role`, signed by those `keys` that `holder` names for it.
pub fn sign<T: Role + Serialize + 'static>(
    role: T,
    holder: &KeyHolder,
    keys: &[&PrivateKey],
) -> Result<SignedRole<T>, String> {
    let keys: Vec<Box<dyn KeySource>> = keys
        .iter()
        .map(|key| Box::new((*key).clone()) as Box<dyn KeySource>)
        .collect();
    let random = SystemRandom::new();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(SignedRole::new(role, holder, &keys, &random))
        .map_err(|e| e.to_string())
}

/// The document as it is published, with sorted fields: `tough` has some in
/// random order.
pub fn encode<T: Role + Serialize>(signed: &Signed<T>) -> Result<Vec<u8>, String> {
    let sorted = serde_json::to_value(signed).map_err(|e| e.to_string())?;
    let mut bytes = serde_json::to_vec_pretty(&sorted).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn hash(bytes: &[u8]) -> Result<Hashes, String> {
    let sha256: Decoded<Hex> =
        serde_json::from_value(sha256(bytes).into()).map_err(|e| e.to_string())?;
    Ok(Hashes {
        sha256,
        _extra: HashMap::new(),
    })
}

/// How a snapshot or timestamp lists a document.
pub fn describe(version: NonZeroU64, bytes: &[u8]) -> Result<Metafile, String> {
    Ok(Metafile {
        length: Some(bytes.len() as u64),
        hashes: Some(hash(bytes)?),
        version,
        _extra: HashMap::new(),
    })
}

/// `days` from now, in whole seconds.
pub fn in_days(days: u16) -> Result<Timestamp, String> {
    let seconds = i64::from(days) * 24 * 60 * 60;
    Timestamp::from_second(Timestamp::now().as_second().saturating_add(seconds))
        .map_err(|e| e.to_string())
}
