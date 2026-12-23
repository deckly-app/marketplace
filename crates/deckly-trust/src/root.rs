//! The pinned root and the environment it is for.

use crate::ENVIRONMENT;
use std::fmt;
use tough::schema::{Root, Signed};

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

/// The root that a client starts from. It never changes: a later root has to
/// be signed by the one before.
#[derive(Clone)]
pub struct TrustRoot {
    pub(crate) environment: Environment,
    pub(crate) bytes: Vec<u8>,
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
            bytes: bytes.to_vec(),
        })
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
