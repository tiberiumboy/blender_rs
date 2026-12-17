use crate::blender::{Blender, BlenderError};
use crate::services::packages::BlenderPath;
use crate::services::packages::{download_link::DownloadLink, package::Package};
use crate::utils::{get_extension, get_valid_arch};
use regex::Regex;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::env::consts;
use std::io::Error as IoError;
use std::path::Path;
use std::sync::OnceLock;
use url::Url;

// I have a situation where I can create this object, but not yet populate the download list.
// There are two ways to load the list, one from page cache, assuming we have already visited the website
// and the second is to load the website content, but also update the page cache to avoid revisitation and suspectible to DDoS/IP ban

#[derive(Debug)]
pub enum BlenderCategoryError {
    InvalidArch(String),
    UnsupportedOS(String),
    NotFound,
    Io(IoError),
}

// Blender Category is a sub page within download.blender.org/release page, this page contains all of the urls associated with arch, os, and bits.
// In this struct, on initialization, we parse the content of this website and generate a structure data we can run functions on.
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct BlenderCategory {
    base_url: Url,
    major: u64,
    minor: u64,
    links: HashMap<Version, Package>,
}

// Partial order based on major and minor version of blender category
impl PartialOrd for BlenderCategory {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(&other))
    }
}

impl Ord for BlenderCategory {
    fn cmp(&self, other: &Self) -> Ordering {
        match self.major.cmp(&other.major) {
            Ordering::Equal => self.minor.cmp(&other.minor),
            ord => ord,
        }
    }
}

// Because Blender category is based on urls, we must compare equal from the source of string instead.
impl PartialEq for BlenderCategory {
    fn eq(&self, other: &Self) -> bool {
        self.base_url.cmp(&other.base_url).is_eq()
    }
}

impl Eq for BlenderCategory {}

static CONTENT_REGEX_EXTRACT: OnceLock<Regex> = OnceLock::new();

// content of https://download.blender.org/release/Blender{major}.{minor}/
impl BlenderCategory {
    fn validate_compatibility(extension: &str, operating_system: &str, architecture: &str) -> bool {
        let current_arch = match get_valid_arch() {
            Ok(arch) => arch,
            _ => return false,
        };

        let valid_ext = match get_extension() {
            Ok(ext) => ext,
            _ => return false,
        };

        extension.eq(valid_ext) && operating_system.eq(consts::OS) && architecture.eq(current_arch)
    }

    // TODO: [BUG] for some reason I was fetching this multiple of times already. Expensive to call. Profile test?
    // should only be called once when this class is created.
    // TODO: Try to make this private as much as possible! this parse content is a hack to help reduce function complexity.
    //       But instead it creates a spaghetti mess. Will handle this with context of some sort in the future.
    pub(crate) fn parse_content(
        content: &str,
        base_url: &Url,
        download_path: impl AsRef<Path>,
    ) -> Result<HashMap<Version, Package>, BlenderCategoryError> {
        // The rule has changed. The extension will not include a period symbol. Additional period will be treated as extension of extension, e.g. tar.xz
        let iter = CONTENT_REGEX_EXTRACT.get_or_init(||Regex::new(
                r#"<a href="(?<url>\w*-(?<major>\d*).(?<minor>\d*).(?<patch>\d*.)-(?<os>\w.*)-(?<arch>\w*)\.(?<ext>.*))">"#,
            ).unwrap());

        let links = iter.captures_iter(&content).map(|c| c.extract()).fold(
            HashMap::new(),
            |mut map, (_, [url, major, minor, patch, os, arch, ext])| {
                // Check and see if the extension is valid
                if Self::validate_compatibility(ext, os, arch) {
                    return map;
                }

                let version = match Blender::parse_partial_version(major, minor, Some(patch)) {
                    Some(version) => version,
                    None => return map,
                };

                // this should succeed no matter what...
                let url = match base_url.join(&url) {
                    Ok(url) => url,
                    Err(e) => {
                        eprintln!("{e:?}");
                        return map;
                    }
                };

                let link = match DownloadLink::from(url, version.clone()) {
                    Ok(link) => link,
                    Err(e) => {
                        eprintln!("{e:?}");
                        return map;
                    }
                };

                if let Ok(package) = Package::check_package(link, &download_path) {
                    map.insert(version, package);
                }

                map
            },
        );

        Ok(links)
    }

    pub(crate) fn new(
        base_url: Url,
        major: u64,
        minor: u64,
        links: HashMap<Version, Package>,
    ) -> Self {
        Self {
            base_url,
            major,
            minor,
            links,
        }
    }

    // fetch latest version of blender if it's available.
    // TODO: Refactor this class down.
    // pub(crate) fn fetch_latest(
    //     &mut self,
    //     download_path: impl AsRef<Path>,
    // ) -> Result<Blender, BlenderCategoryError> {
    //     // first I need is pop the entry from the links vector, as we're going to mutate the value.
    //     let package = self
    //         .links
    //         .iter()
    //         .fold(None, |result: Option<&Package>, (version, link)| {
    //             if let Some(latest) = result {
    //                 if latest.get_version().ge(version) {
    //                     return result;
    //                 }
    //             }
    //             Some(link)
    //         })
    //         .ok_or(BlenderCategoryError::NotFound)?;

    //     let target_version = package.get_version().clone();
    //     let package = self
    //         .links
    //         .remove(&target_version)
    //         .expect("Would expect at least a valid location?");

    //     let link = package.get_package_ready(download_path)?;
    //     let blender = link.get_blender().ok_or(BlenderCategoryError::NotFound)?;
    //     if let Some(old_value) = self.links.insert(link.get_version().clone(), link) {
    //         eprintln!("Not possible? Value must have been popped to mutate value before insert back in \n{old_value:?}");
    //     }
    //     Ok(blender)
    // }

    // Function renamed from retrieve
    /// Retrieve blender if it already installed, otherwise install from known source and return blender.
    pub fn get_blender(
        &mut self,
        download_path: impl AsRef<Path>,
        target_version: &Version,
    ) -> Result<Blender, BlenderError> {
        // pop entry. we can mutate this now.
        let package = self
            .links
            .remove(target_version)
            .ok_or(BlenderError::ExecutableNotFound(()))?;

        // repeated method as described above:
        let link = package.get_package_ready(download_path)?;
        let blender = link.get_blender().ok_or(BlenderCategoryError::NotFound)?;

        // append back to the record.
        if let Some(old_value) = self.links.insert(target_version.clone(), link) {
            eprintln!("Somehow received a record updated? Not possible? {old_value:?}");
        }
        Ok(blender)
    }

    pub fn get_packages(&self) -> Vec<&Package> {
        self.links
            .iter()
            .map(|(_, package)| package)
            .collect::<Vec<&Package>>()
    }

    // return the version range for this category
    #[allow(dead_code)] // allowing this dead code in case other developer like to have access to this info
    pub fn get_version(&self) -> Version {
        Version::new(self.major, self.minor, 0) // will always be the lowest patch for category only.
    }

    pub fn version_match(&self, version: &Version) -> bool {
        self.major.eq(&version.major) && (version.minor == 0 || self.minor.eq(&version.minor))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::services::portal::tests::{mock_base_url, mock_get_parent};

    use super::*;

    pub(crate) fn mock_blender_category(version: Option<&Version>) -> BlenderCategory {
        let url = mock_base_url();
        let major = match version {
            Some(v) => v.major,
            None => 4,
        };
        let minor = match version {
            Some(v) => v.minor,
            None => 2,
        };
        let base_url = url
            .join(&mock_get_parent(major, minor))
            .expect("Should join successfully");
        BlenderCategory::new(base_url, major, minor, Default::default())
    }

    #[test]
    fn ensure_version_match_succeed() {
        let mock = mock_blender_category(Some(&Version::new(4, 2, 0)));
        let version = mock.get_version();
        let unmatched = Version::new(4, 1, 0);
        let acceptable = Version::new(4, 0, 0);
        assert!(mock.version_match(&version));
        assert_eq!(mock.version_match(&unmatched), false);
        assert_eq!(mock.version_match(&acceptable), true);
    }

    #[test]
    fn ensure_partial_order_implementation_succeed() {
        let category = mock_blender_category(None);
        let mut identical = mock_blender_category(None);
        let newer = mock_blender_category(Some(&Version::new(4, 3, 0)));
        // this will have a different url path than the category we're testing against. However, partial order ignores urls.
        identical.base_url = mock_base_url();
        let recent = mock_blender_category(Some(&Version::new(3, 2, 0)));
        assert!(category.partial_cmp(&newer).is_some_and(|f| f.is_le()));
        assert!(category.partial_cmp(&identical).is_some_and(|f| f.is_eq()));
        assert!(category.partial_cmp(&recent).is_some_and(|f| f.is_ge()));
    }

    #[test]
    fn assure_get_version_succeed() {
        let category = mock_blender_category(None);
        let target_version = Version::new(category.major, category.minor, 0);
        let result = category.get_version();
        assert_eq!(result, target_version);
    }

    #[test]
    fn assure_get_package_succeed() {
        // because we're using mock version, there's no package loaded.
        let category = mock_blender_category(None);
        let result = category.get_packages();
        assert!(result.is_empty());
    }

    #[test]
    fn assure_category_partial_eq_succeed() {
        let mut lhs = mock_blender_category(None);
        let rhs = mock_blender_category(None);
        assert!(lhs.eq(&rhs));
        lhs.base_url = lhs.base_url.join("/dev/null").expect("Should be valid");
        assert_ne!(lhs, rhs);
    }
}
