//! The pinned root and the environment it is for.

use crate::ENVIRONMENT;
use std::fmt;
use std::num::NonZeroU64;
use tough::schema::{Role, RoleType, Root, Signed};

/// The production root. The owner has not provisioned one, so a production
/// client accepts nothing. The file added here holds public keys only.
const PRODUCTION: Option<&[u8]> = None;

/// Which clients a root is for. Every root has the name in its signed part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Production,
    #[cfg(feature = "test-trust")]
    Test,
}

impl Environment {
    fn name(self) -> &'static str {
        match self {
            Self::Production => "production",
            #[cfg(feature = "test-trust")]
            Self::Test => "test",
        }
    }

    /// Refuses a root that is not explicitly for this environment.
    pub fn check(self, root: &Root) -> Result<(), String> {
        let name = self.name();
        if !matches!(root._extra.get(ENVIRONMENT), Some(claim) if claim == name) {
            return Err(format!("this is not a {name} root"));
        }
        // Else files change under their name while clients read them.
        if !root.consistent_snapshot {
            return Err("the root does not ask for consistent snapshots".into());
        }
        Ok(())
    }
}

/// A root that a client trusts. It starts from the one that comes with
/// Deckly and never changes; each later root has to be signed by the one
/// before.
#[derive(Clone)]
pub struct TrustRoot {
    environment: Environment,
    root: Signed<Root>,
    bytes: Vec<u8>,
}

impl TrustRoot {
    /// The root of the real Marketplace. An error until there is one.
    pub fn production() -> Result<Self, String> {
        let root = PRODUCTION.ok_or("this version of Deckly has no production root")?;
        Self::pin(Environment::Production, root)
    }

    /// A disposable root, for test clients only.
    #[cfg(feature = "test-trust")]
    pub fn test(root: &[u8]) -> Result<Self, String> {
        Self::pin(Environment::Test, root)
    }

    fn pin(environment: Environment, bytes: &[u8]) -> Result<Self, String> {
        let fail = |e: &dyn fmt::Display| format!("the trust root is not valid: {e:.200}");
        let root: Signed<Root> = serde_json::from_slice(bytes).map_err(|e| fail(&e))?;
        environment.check(&root.signed)?;
        root.signed.verify_role(&root).map_err(|e| fail(&e))?;
        Ok(Self {
            environment,
            root,
            bytes: bytes.to_vec(),
        })
    }

    /// The next root, if this one has signed it. `tough` can do this too, but
    /// only together with the documents after it, and it does not know about
    /// environments.
    pub(crate) fn follow(&self, next: &str) -> Result<Self, String> {
        let next = Self::pin(self.environment, next.as_bytes())?;
        self.verify(&next.root)?;
        if next.version().get() != self.next_version() {
            return Err(format!("it is version {}", next.version()));
        }
        Ok(next)
    }

    /// The last of `roots`, which follow this one.
    pub(crate) fn follow_all(&self, roots: &[String]) -> Result<Self, String> {
        roots
            .iter()
            .try_fold(self.clone(), |root, next| root.follow(next))
    }

    /// Whether the keys in this root signed `document`.
    pub(crate) fn verify<T: Role>(&self, document: &Signed<T>) -> Result<(), String> {
        let signed = self.root.signed.verify_role(document);
        signed.map_err(|e| e.to_string())
    }

    /// A role can still name a key that the new root no longer contains.
    pub(crate) fn same_signers(&self, next: &Self) -> bool {
        let old = &self.root.signed;
        let new = &next.root.signed;
        [RoleType::Timestamp, RoleType::Snapshot]
            .into_iter()
            .all(|role| {
                let keys = old.roles.get(&role);
                keys == new.roles.get(&role)
                    && keys.is_none_or(|keys| {
                        keys.keyids
                            .iter()
                            .all(|id| old.keys.get(id) == new.keys.get(id))
                    })
            })
    }

    pub(crate) fn version(&self) -> NonZeroU64 {
        self.root.signed.version
    }

    pub(crate) fn next_version(&self) -> u64 {
        self.version().get().saturating_add(1)
    }

    /// The signed root, unchanged. It has public keys only.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for TrustRoot {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "TrustRoot({})", self.environment.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Authority;

    /// There is no public way to pin another production root, so this is
    /// the check that would meet a test root put in its place.
    #[test]
    fn a_test_root_cannot_become_the_production_root() {
        let test = Authority::new().unwrap();
        let error = TrustRoot::pin(Environment::Production, test.first_root()).unwrap_err();
        assert_eq!(error, "this is not a production root");
    }
}
