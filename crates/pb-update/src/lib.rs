//! What the update check needs: a version number, the project's release address and the reading of
//! GitHub's release list. Nothing is downloaded or installed; the apps only open the release page.

pub mod releases;

/// A release page the app may open starts with this.
pub const RELEASE_URL_PREFIX: &str = "https://github.com/Lin-2352/phone-bridge/releases/";

/// `major.minor.patch`; anything else (pre-release tags included) is not a version we offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let mut it = s.split('.');
        let v = Version(
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
            it.next()?.parse().ok()?,
        );
        it.next().is_none().then_some(v)
    }
}
