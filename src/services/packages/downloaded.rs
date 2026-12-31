#[cfg(target_os = "macos")]
use crate::blender::MACOS_PATH;
use crate::services::packages::bundle::Bundle;
use crate::services::packages::package::{Package, PackageT};
use crate::{services::packages::download_link::DownloadLink, utils::get_extension};
use semver::Version;
use serde::{Deserialize, Serialize};
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
use std::env::consts::OS;
use std::io::{Error as IoError, ErrorKind};
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Downloaded {
    origin: DownloadLink,
    content: PathBuf,
}

impl Downloaded {
    pub(crate) fn new(origin: DownloadLink, content: PathBuf) -> Downloaded {
        Self { origin, content }
    }

    // return the path of execution entry point (mac specific)
    fn get_executable_path(&self) -> Result<PathBuf, IoError> {
        let path = self.get_content_path()?;
        cfg_select! {
            target_os = "macos" => Ok(path.join("Blender.app").join(MACOS_PATH)),
            target_os = "linux" => Ok(path.join("blender")),
            target_os = "windows" => Ok(path.join("Blender.exe")),
            _ => Err(IoError::new(ErrorKind::Unsupported, OS))
            // _ => Err(BlenderCategoryError::UnsupportedOS(OS.into())),
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    fn get_content_path(&self) -> Result<PathBuf, BlenderCategoryError> {
        Err(BlenderCategoryError::UnsupportedOS(OS.into()))
    }

    // return the destination of application source and bundle (mac specific)
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn get_content_path(&self) -> Result<PathBuf, IoError> {
        let ext = get_extension().map_err(|e| IoError::new(ErrorKind::Unsupported, e))?;
        // A hack- get_extension does not include period, so we need to include the period to generate the folder name correctly
        // TODO: is there a better way to handle this extension replacement?
        let folder_name = self.origin.get_file_name().replace(&format!(".{ext}"), ""); // remove the extension
        Ok(self.content.parent().unwrap().join(folder_name))
    }

    // Currently being used for MacOS (I wonder if I need to do the same for windows?)
    #[cfg(target_os = "macos")]
    fn copy_dir_all(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> Result<(), IoError> {
        use std::fs;

        fs::create_dir_all(&dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                Self::copy_dir_all(entry.path(), dst.as_ref().join(entry.file_name())).unwrap();
            } else {
                fs::copy(entry.path(), dst.as_ref().join(entry.file_name()))?;
            }
        }
        Ok(())
    }

    /// Extract tar.xz file from destination path, and return blender executable path
    // TODO: Tested on Linux - something didn't work right here. Need to investigate/debug through
    #[cfg(target_os = "linux")]
    fn extract_content(
        download_path: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<PathBuf, IoError> {
        use std::fs::File;
        use tar::Archive;
        use xz::read::XzDecoder;

        let path = download_path.as_ref();
        // Get file handler to download location
        let file = File::open(path)?;

        // decode compressed xz file
        let tar = XzDecoder::new(file);

        // unarchive content from decompressed file
        let mut archive = Archive::new(tar);

        let destination = destination.as_ref();

        // extract content to destination
        archive.unpack(destination)?;

        // return extracted executable path
        Ok(destination.join("blender"))
    }

    /// Mounts dmg target to volume, then extract the contents to a new folder using the folder_name,
    /// lastly, provide a path to the blender executable inside the content.
    #[cfg(target_os = "macos")]
    fn extract_content(
        download_path: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<PathBuf, IoError> {
        use crate::blender::MACOS_PATH;
        use dmg::Attach;
        use std::fs;
        const APP_NAME: &str = "Blender.app";

        let source = download_path.as_ref();
        let dst = destination.as_ref();

        if !dst.exists() {
            let _ = fs::create_dir_all(&dst)?;
        }

        // now append the app name and set that as our unpack destination.
        let dst = dst.join(APP_NAME);

        let dmg = Attach::new(&source).attach()?; // attach dmg to volume
        let src = PathBuf::from(&dmg.mount_point.join(APP_NAME)); // create source path from mount point
        Self::copy_dir_all(&src, &dst)?; // Extract content inside Blender.app to destination
        dmg.detach()?; // detach dmg volume
        Ok(dst.join(MACOS_PATH)) // return path with additional path to invoke blender directly
    }

    // TODO: verify this is working for windows (.zip)?
    #[cfg(target_os = "windows")]
    fn extract_content(
        download_path: impl AsRef<Path>,
        folder_name: &str, // TODO: Change this to destination instead.
    ) -> Result<PathBuf, Error> {
        use std::fs::File;
        use zip::ZipArchive;

        let source = download_path.as_ref();
        //  On windows, unzipped content includes a new folder underneath. Instead of doing this, we will just unzip from the parent instead... weird
        let zip_loc = source.parent().unwrap();
        let output = zip_loc.join(folder_name);

        // check if the directory exist
        match &output.exists() {
            // if it does, check and see if blender exist.
            true => {
                // if it does exist, then we can skip extracting the file entirely.
                if output.join("Blender.exe").exists() {
                    return Ok(output.join("Blender.exe"));
                }
            }
            _ => {}
        }

        let file = File::open(source).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        if let Err(e) = archive.extract(zip_loc) {
            println!("Unable to extract content to target: {e:?}");
        }

        Ok(output.join("Blender.exe"))
    }

    // TODO: Getting error that err variant is too large. 176 bytes
    pub fn check_unpacked(self) -> Result<Bundle, IoError> {
        // here we would navigate to the extracted directory based on the rules generated in this struct, if the path to executable exist, then return Bundle, otherwise return itself.
        // assuming the logic goes - in the same path destination as compressed content, there should be a folder containing the extracted content.
        let executable_path = self.get_executable_path()?;
        if executable_path.exists() {
            Ok(Bundle::new(self, executable_path))
        } else {
            Err(IoError::new(
                ErrorKind::NotFound,
                format!("{executable_path:?}"),
            ))
        }
    }

    pub fn extract(self) -> Package {
        let destination = match self.get_content_path() {
            Ok(path) => path,
            Err(e) => {
                eprintln!("Unable to find content path! {e:?}");
                return Package::Downloaded(self);
            }
        };
        match Self::extract_content(&self.content, destination) {
            Ok(executable_path) => Package::Bundle(Bundle::new(self, executable_path)),
            Err(e) => {
                eprintln!("Unable to Extract Contents: {e:?}");
                Package::Downloaded(self)
            }
        }
    }
}

impl PackageT for Downloaded {
    fn get_version(&self) -> &Version {
        self.origin.get_version()
    }
}

impl From<Downloaded> for DownloadLink {
    fn from(value: Downloaded) -> Self {
        value.origin
    }
}

impl From<Downloaded> for PathBuf {
    fn from(value: Downloaded) -> Self {
        value.content
    }
}

impl From<Downloaded> for Url {
    fn from(value: Downloaded) -> Self {
        value.origin.get_download_url().to_owned()
    }
}

impl From<Downloaded> for Version {
    fn from(value: Downloaded) -> Self {
        value.origin.into()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::services::packages::download_link::tests::mock_downloadlink;
    use std::{fs, str::FromStr};

    pub(crate) fn mock_downloaded() -> Downloaded {
        let path = PathBuf::from_str("./").expect("Should be valid for unit test purposes");
        let path = fs::canonicalize(path).expect("Should expand path fully");
        let download_link = mock_downloadlink();
        Downloaded::new(download_link, path.to_path_buf())
    }

    #[test]
    fn assure_get_executable_path_succeed() {
        let mock = mock_downloaded();
        let result = mock.get_executable_path();
        assert!(result.is_ok());
    }

    #[test]
    fn assure_get_content_path_succeed() {
        let downloaded = mock_downloaded();
        let result = downloaded.get_content_path();

        assert!(result.is_ok());
    }

    // #[test]
    // fn assure_extract_content_succeed() {
    //     // TODO: impl a temp compress file
    //     let test_file: PathBuf = fs::canonicalize(PathBuf::from("./")).expect("Should have a valid location!");
    //     panic!("Impl a temp compress file to test this unit test");
    // }

    #[test]
    fn assure_extract_content_error_on_invalid_path() {
        // Assure that empty file path should return error
        let path = PathBuf::new();
        let destination =
            fs::canonicalize(PathBuf::from("./")).expect("Should resolve to absolute path!");
        let result = Downloaded::extract_content(path, destination);
        assert!(result.is_err());

        // assure that invalid compressed file should return error
        // let file =
    }

    #[test]
    fn assure_get_extension_succeed() {
        let extension = get_extension();
        assert!(extension.is_ok());
    }

    #[test]
    fn assure_get_version_succeed() {
        let downloads = mock_downloaded();
        assert!(downloads.get_version().eq(downloads.origin.get_version()));
    }

    #[test]
    fn assure_check_unpacked_mock_should_error() {
        let mock = mock_downloaded();
        let result = mock.check_unpacked();
        assert!(result.is_err());
    }

    #[test]
    fn assure_mock_extract_returns_package_download() {
        // mock download does not have valid paths, so it should be expected to return Package::Downloaded(), the same as mock_type
        let bundle = mock_downloaded();
        let package = bundle.clone().extract();
        assert_eq!(package, Package::Downloaded(bundle));
    }
}
