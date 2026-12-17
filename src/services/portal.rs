use crate::blender::Blender;
use crate::services::category::{BlenderCategory, BlenderCategoryError};
use crate::services::packages::package::Package;
use crate::{blender::ManagerError, page_cache::PageCache};
use regex::Regex;
use semver::Version;
use std::cmp::Ordering;
use std::env::consts::{ARCH, OS};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, OnceLock};
use url::Url;

// I want this struct to remain private.
// This struct should be used as an component to fetch from reliable resources.
// alternatively, I could swap this out and use my own custom storage solution.
#[derive(Debug)]
pub(crate) struct Portal {
    // list of category on download.blender.org
    list: Vec<BlenderCategory>,

    // Path to install and download zip content - Usually driven by BlenderConfig
    download_path: PathBuf,
}

static BASE_URL: OnceLock<Url> = OnceLock::new();

impl Portal {
    const ROOT_URL: &str = "https://download.blender.org/release/";

    fn new(download_path: PathBuf, list: Vec<BlenderCategory>) -> Self {
        Self {
            list,
            download_path,
        }
    }

    // Only used in this state. also using for unit test
    #[inline]
    fn get_parent(major: u64, minor: u64) -> String {
        format!("Blender{major}.{minor}")
    }

    fn get_base_url() -> Url {
        BASE_URL
            .get_or_init(|| Url::parse(Portal::ROOT_URL).expect("const should parse correctly?"))
            .clone()
    }

    // function generator for closures in regex patterns.
    fn generate_blender_category(
        // parent: &Url,
        // url: &str,
        path: &Url,
        major: u64,
        minor: u64,
        download_path: &Path,
        cache: &mut PageCache,
    ) -> Option<BlenderCategory> {
        // Append the download path to the category's folder path.
        // E.g. ~/Downloads/Blender/Blender4.2/
        let destination_path = download_path.join(Self::get_parent(major, minor));

        if let Ok(content) = &cache.fetch_or_update(&path) {
            if let Ok(links) = BlenderCategory::parse_content(&content, &path, &destination_path) {
                // TODO: Remove clone to avoid memory allocation
                return Some(BlenderCategory::new(path.clone(), major, minor, links));
            }
        }
        None
    }

    /// This method will fetch the list of blender category that's listed under download.blender.org/releases webpage.
    /// This helps prefetch information ahead of time for cache lookup. It does require a bit of initial setup to ensure
    /// files are available and ready to be used. Note we will not download Blender until we receive user invocation to do so.
    pub fn fetch(
        download_path: impl AsRef<Path>,
        cache: &mut PageCache,
    ) -> Result<Self, ManagerError> {
        static DETAIL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"<a href="(?<url>.*)">Blender(?<major>[3-9]|\d{1,}).(?<minor>\d*)/</a>"#)
                .unwrap()
        });

        let parent = Self::get_base_url();

        // we fetch the content from the website above.
        let content = cache
            .fetch_or_update(&parent)
            .map_err(ManagerError::IoError)?;

        // Omit any blender version 2.8 and below
        // TODO: BUG: It's not omitting version 2.8 and below. Would like to omit any version 3.8 and below for now.
        let iter = DETAIL_REGEX.captures_iter(&content);

        let mut list = iter.map(|c| c.extract()).fold(
            Vec::new(),
            |mut map: Vec<BlenderCategory>, (_, [url, major, minor])| {
                let version = match Blender::parse_partial_version(major, minor, None) {
                    Some(v) => v,
                    None => return map,
                };

                if let Ok(path) = parent.join(url) {
                    if let Some(category) = Portal::generate_blender_category(
                        &path,
                        version.major,
                        version.minor,
                        download_path.as_ref(),
                        cache,
                    ) {
                        map.push(category);
                    }
                }
                map
            },
        );

        list.sort_by(|a, b| b.cmp(a));
        Ok(Self::new(download_path.as_ref().to_path_buf(), list))
    }

    // TODO: Find a better way to deal with this
    // why do i want to get blender state?
    fn get_blender_state_by_version(&mut self, version: &Version) -> Option<&mut BlenderCategory> {
        // need to pop the element from the collection.
        self.list.iter_mut().fold(None, |result, item| {
            if !item.version_match(&version) {
                return result;
            }

            if let Some(latest) = &result {
                if let Ordering::Less = latest.cmp(&item) {
                    return result;
                }
            }

            Some(item)
        })
    }

    pub fn get_downloads(&self) -> Vec<&Package> {
        let mut result = Vec::with_capacity(self.list.capacity());
        for item in &self.list {
            let mut col = item.get_packages();
            result.append(&mut col);
        }
        result
    }

    pub fn check_compressed_blender_by_file_name(&self, zip_file_name: &str) -> Option<PathBuf> {
        self.list.iter().fold(None, |_, category| {
            category.get_packages().iter().find_map(|package| {
                let path = match package {
                    Package::Downloaded(downloaded) => Some(downloaded.content.clone()),
                    Package::Bundle(bundle) => Some(bundle.content.content.clone()),
                    _ => None,
                };

                if let Some(zip) = &path {
                    if zip.eq(zip_file_name) {
                        return path;
                    }
                }
                None
            })
        })
    }

    /// retrieve the blender executable if it's already downloaded, otherwise download the executable and return Blender instance.
    /// Should we download the blender instances from the internet?
    #[deprecated(note = "This is not used? Is this true?")]
    #[allow(dead_code)]
    pub fn fetch_blender(&mut self, version: &Version) -> Result<Blender, ManagerError> {
        let download_path = self.download_path.clone();
        if let Some(category) = self.get_blender_state_by_version(version) {
            // return category
            //     .get_blender(&download_path, version)
            //     .map_err(ManagerError::Category);
            return match category.get_blender(&download_path, version) {
                Ok(blender) => Ok(blender),
                Err(e) => {
                    let err = match e {
                        BlenderCategoryError::InvalidArch(arch) => {
                            ManagerError::UnsupportedArch(arch)
                        }
                        BlenderCategoryError::UnsupportedOS(os) => ManagerError::UnsupportedOS(os),
                        BlenderCategoryError::NotFound => ManagerError::DownloadNotFound {
                            arch: "".into(),
                            os: "".into(),
                            url: "".into(),
                        },
                        BlenderCategoryError::Io(error) => ManagerError::IoError(error),
                    };
                    Err(err)
                }
            };
        }

        Err(ManagerError::FetchError("Unknown, reached EOF!".to_owned()))
    }

    /// Download Blender of matching version, install on this machine, and returns blender struct.
    /// This function will update PageCache if not previously visited. Hence mutation requirement.
    // TODO: could this be made async?
    pub(crate) fn download_blender(&mut self, version: &Version) -> Result<Blender, ManagerError> {
        // TODO: As a extra security measure, I would like to verify the hash of the content before extracting the files.
        // Main reason for fetching consts lib was to identify the host target hardware machine to provide extended diagnostic to manager for more info debugging through.
        let download_path = &self.download_path.clone();

        let category =
            self.get_blender_state_by_version(version)
                .ok_or(ManagerError::DownloadNotFound {
                    arch: ARCH.to_owned(),
                    os: OS.to_owned(),
                    url: format!(
                        "Blender version {}.{} for {}-{} was not found!",
                        version.major, version.minor, OS, ARCH
                    ),
                })?;
        // generate a destination for the folder path
        // e.g. ~/Downloads/Blender/Blender4.3/
        let destination = download_path.join(Self::get_parent(version.major, version.minor));
        category
            .get_blender(destination, &version)
            .map_err(ManagerError::BlenderError)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::services::category::tests::mock_blender_category;

    pub fn mock_portal(download_path: Option<PathBuf>) -> Portal {
        let list = Vec::new();
        let download_path = download_path.unwrap_or_default();

        Portal {
            list,
            download_path,
        }
    }

    pub fn mock_base_url() -> Url {
        Portal::get_base_url()
    }

    pub fn mock_get_parent(major: u64, minor: u64) -> String {
        Portal::get_parent(major, minor)
    }

    #[test]
    fn assure_new_succeed() {
        let portal = mock_portal(None);
        assert!(portal.list.is_empty());
        assert!(portal.download_path.eq(&PathBuf::default()))
    }

    #[test]
    fn assure_get_parent_succeed() {
        let str = Portal::get_parent(5, 2);
        assert_eq!("Blender5.2", str);
    }

    #[test]
    fn assure_get_base_url_succeed() {
        let parent = Portal::get_base_url();
        assert!(Url::parse(Portal::ROOT_URL).is_ok_and(|p| p.eq(&parent)));
    }

    #[test]
    fn assure_generate_blender_category_succeed() {
        let base = Url::parse(Portal::ROOT_URL).expect("Should parse successfully?");
        let url = base.join("Blender5.2/").expect("Should join successfully?");
        let major = 5;
        let minor = 2;
        // need a valid download path...
        let download_path = PathBuf::new();
        let mut cache = PageCache::default();

        let category =
            Portal::generate_blender_category(&url, major, minor, &download_path, &mut cache);
        assert!(category.is_some());

        // TODO: How do I make it return None?
        let url = Url::parse("http://badurl").expect("Should parse succcessfully?");
        let category =
            Portal::generate_blender_category(&url, major, minor, &download_path, &mut cache);
    }

    #[test]
    fn assure_get_blender_state_by_version_succeed() {
        let version = Version::new(4, 2, 0);
        let mut mock = mock_portal(None);
        let result = mock.get_blender_state_by_version(&version);
        assert!(result.is_none());

        let new_category = mock_blender_category(Some(&Version::new(5, 2, 0)));
        let recent_category = mock_blender_category(Some(&version));
        let old_category = mock_blender_category(Some(&Version::new(4, 1, 0)));
        let mut list = vec![new_category, old_category, recent_category];
        mock.list.append(&mut list);
        let result = mock.get_blender_state_by_version(&version);
        assert!(result.is_some_and(|c| c.version_match(&version)));
    }

    #[test]
    fn assure_get_downloads_succeed() {
        let mut mock = mock_portal(None);
        let list = mock.get_downloads();
        // should contain no download list from mock
        assert_eq!(list.iter().count(), 0);

        let new_category = mock_blender_category(Some(&Version::new(5, 2, 0)));
        let recent_category = mock_blender_category(None);
        let old_category = mock_blender_category(Some(&Version::new(4, 1, 0)));
        let mut list = vec![new_category, old_category, recent_category];
        mock.list.append(&mut list);
        let list = mock.get_downloads();
        // currently all of the mock_blender_category does not have any links collection, therefore the number of links exported from mock will be 0.
        assert_eq!(list.iter().count(), 0);
    }

    // #[test]
    // fn assure_successful_blender_download() {
    //     let download_path = PathBuf::new(); // TODO: Find a place to download and save blender.
    //     let portal = mock_portal(Some(download_path));
    // }
}
