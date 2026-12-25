//! Compare release versions and build the address of a release page.

use std::fmt;

const RELEASES: &str = "https://github.com/BBguss/Nouwall/releases/tag/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u32,
    minor: u32,
    patch: u32,
}

impl Version {
    /// `v1.2.3` or `1.2.3`. Anything else, also pre-releases, is `None`.
    pub fn parse(tag: &str) -> Option<Self> {
        let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.').map(|p| {
            let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        });
        let v = Self { major: parts.next()??, minor: parts.next()??, patch: parts.next()?? };
        parts.next().is_none().then_some(v)
    }

    /// Built from the parsed numbers, so an answer from the network can never
    /// name another page.
    pub fn release_page(&self) -> String {
        format!("{RELEASES}v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn compares_numbers_not_text() {
        assert!(v("v0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert!(v("0.2.1") > v("0.2.0"));
        assert_eq!(v("v0.2.0"), v("0.2.0"));
    }

    #[test]
    fn rejects_everything_else() {
        for s in ["", "v", "1", "1.2", "1.2.3.4", "1.2.3-rc1", "v1.2.x", "+1.2.3", "1..3", " 1.2.3", "vv1.2.3", "99999999999.0.0", "1.2.3/../../evil"] {
            assert_eq!(Version::parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn page_address() {
        assert_eq!(v("0.2.0").release_page(), "https://github.com/BBguss/Nouwall/releases/tag/v0.2.0");
    }

    #[test]
    fn the_version_of_this_build_is_valid() {
        assert!(Version::parse(env!("CARGO_PKG_VERSION")).is_some());
    }
}
