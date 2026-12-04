//! Text that must not be logged or left in memory: a secret key, a backup's contents.

use zeroize::Zeroizing;

/// Secret text. Its `Debug` prints no part of it, and its memory is wiped
/// when it drops. Read it with [`SecretString::expose`], at the one place
/// that shows or copies it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(secret: String) -> Self {
        Self(Zeroizing::new(secret))
    }

    /// The secret itself. A copy made from this is the caller's to wipe.
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl From<String> for SecretString {
    fn from(secret: String) -> Self {
        Self::new(secret)
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::SecretString;

    #[test]
    fn debug_never_prints_the_secret() {
        let secret = SecretString::new("nsec1verysecret".to_owned());
        let shown = format!("{secret:?} {:?}", Some(&secret));
        assert!(!shown.contains("nsec1"));
        assert_eq!(secret.expose(), "nsec1verysecret");
    }
}
