use crate::services::packages::{downloaded::Downloaded, package::PackageT};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Error as IoError, ErrorKind},
    path::{Path, PathBuf},
};
use url::Url;

#[derive(Debug)]
pub enum DownloadLinkError {
    /// File does not exist
    NotFound,
    /// Generic download failure
    Io(IoError),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct DownloadLink {
    /// File name
    file_name: String, // contains extensions!
    /// Download origin source
    download_url: Url,
    /// Blender version
    version: Version,
}

impl DownloadLink {
    // pub(crate) is used for unit testing squite.
    pub(crate) fn new(file_name: String, download_url: Url, version: Version) -> DownloadLink {
        Self {
            file_name,
            download_url,
            version,
        }
    }

    pub fn from(url: Url, version: Version) -> Result<DownloadLink, IoError> {
        let name = url
            .path_segments()
            .ok_or(IoError::new(
                ErrorKind::NotFound,
                "Unable to fetch path segments from url!",
            ))?
            .next_back()
            .ok_or(IoError::new(
                ErrorKind::NotFound,
                "Unable to fetch last path segments from url!",
            ))?
            .to_owned();

        Ok(Self::new(name, url, version))
    }

    #[inline]
    fn download_path(&self, install_path: impl AsRef<Path>) -> PathBuf {
        let path = install_path.as_ref();

        // TODO: Strange branching from AI
        if !path.is_absolute() {
            path.join(&self.file_name)
        } else {
            path.join("Blender").join(&self.file_name)
        }
    }

    pub fn get_file_name(&self) -> &str {
        &self.file_name
    }

    /// Return the url path to download from
    pub fn get_download_url(&self) -> &Url {
        &self.download_url
    }

    /// Return the version associated with download link
    pub fn get_version(&self) -> &Version {
        &self.version
    }

    /// Check if the file already exists at the destination
    /// Returns Ok(Downloaded) if file exists, Err(DownloadLink) otherwise
    pub fn check_content_exist(
        self,
        destination: impl AsRef<Path>,
    ) -> Result<Downloaded, DownloadLinkError> {
        let path = self.download_path(destination);
        if path.exists() {
            Ok(Downloaded::new(self, path))
        } else {
            Err(DownloadLinkError::NotFound)
        }
    }

    /// Download the file to the specified destination
    pub fn download(self, destination: impl AsRef<Path>) -> Result<Downloaded, IoError> {
        // Create parent directories if they don't exist
        fs::create_dir_all(&destination)?;

        let target = self.download_path(destination);

        // Only download if file doesn't exist
        if !target.exists() {
            // Download the file from the internet
            let response = attohttpc::get(self.download_url.as_str()).send()?;
            let data = response.bytes()?;
            fs::write(&target, &data)?;
        }

        // Assume the file we download are zipped/compressed.
        Ok(Downloaded::new(self, target))
    }
}

impl From<DownloadLink> for String {
    fn from(value: DownloadLink) -> Self {
        value.file_name
    }
}

impl From<DownloadLink> for Url {
    fn from(value: DownloadLink) -> Url {
        value.download_url
    }
}

impl From<DownloadLink> for Version {
    fn from(value: DownloadLink) -> Self {
        value.version
    }
}

impl From<DownloadLink> for PathBuf {
    fn from(value: DownloadLink) -> Self {
        // where would insetall_path be located?
        // TODO: Find a way to get a download preference location. For now, assume path from cursor.
        let install_path = Path::new("./");
        value.download_path(install_path)
    }
}

impl PackageT for DownloadLink {
    fn get_version(&self) -> &Version {
        &self.version
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*; // I'm using super here, thus able to see and access all function implementations?

    pub(crate) fn mock_downloadlink() -> DownloadLink {
        let version = Version::new(4, 0, 1);
        let file_name = "test_file.txt".to_owned();
        let example = fs::canonicalize(PathBuf::from("./")).unwrap();
        let download_url = Url::from_file_path(example.clone()).unwrap();
        DownloadLink::new(file_name, download_url, version)
    }

    #[test]
    fn assure_new_succeed() {
        let mock = mock_downloadlink();
        assert!(mock.version.eq(&Version::new(4, 0, 1)));
    }

    #[test]
    fn assure_download_path_succeed() {
        let mock = mock_downloadlink();
        let path = mock.download_path(mock.download_url.as_str());
        assert_eq!(
            PathBuf::from(mock.download_url.to_string()).join(mock.file_name),
            path
        );
    }

    #[test]
    fn assure_mock_download_errors() {
        let mock = mock_downloadlink();
        let destination =
            fs::canonicalize(PathBuf::from("./")).expect("Should expand to absolute path!");
        let result = mock.download(destination);
        assert!(result.is_err());
    }

    #[test]
    fn assure_get_download_url_succeed() {
        let mock = mock_downloadlink();
        let url = mock.get_download_url();
        assert_eq!(url, &mock.download_url);
    }

    #[test]
    fn assure_get_version_succeed() {
        let mock = mock_downloadlink();
        let version = mock.get_version();
        assert_eq!(version, &mock.version);
    }

    // TODO: before uncommenting below - find a way to mock attohttpc for unit test purposes
    // #[test]
    // fn assure_download_succeed() {
    //     let mock = mock_downloadlink();
    //     let destination = dirs::download_dir().expect("Must have a path to download!");
    //     let destination = destination.join("Blender/");
    //     let result = mock.download(destination);
    //     assert!(result.is_ok());
    // }

    #[cfg(target_os = "macos")]
    #[test]
    fn assure_copy_dir_all_succeed() {}
}
