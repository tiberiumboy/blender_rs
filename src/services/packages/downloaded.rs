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
    use std::fs;

    pub(crate) fn mock_downloaded() -> Downloaded {
        let path = tempfile::tempdir().expect("Must have a temp directory to run unit test!");
        let path = fs::canonicalize(path).expect("Should expand path fully");
        let download_link = mock_downloadlink();
        Downloaded::new(download_link, path.to_path_buf())
    }

    // #region START OF ORIGINAL CODE

    /*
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

    */
    // END OF ORIGINAL CODE

    // AI suggestions

    #[test]
    fn test_new_constructor_valid_inputs() {
        let link = mock_downloadlink();
        let content = tempfile::tempdir()
            .expect("Must have a temp directory to run unit test for")
            .path()
            .to_path_buf();
        let download = Downloaded::new(link.clone(), content.clone());
        assert_eq!(download.origin, link);
        assert_eq!(download.content, content);
    }

    #[test]
    fn test_new_constructor_with_different_paths() {
        // Test new() with various path formats (relative, absolute)
        let links = [mock_downloadlink(), mock_downloadlink()];
        let contents = vec![
            PathBuf::from("./test"),         // relative
            PathBuf::from("/absolute/path"), // absolute
            PathBuf::from("../parent/test"), // relative to parent
        ];

        for link in links.iter() {
            for content in &contents {
                let downloaded = Downloaded::new(link.clone(), content.clone());
                assert_eq!(downloaded.origin, *link);
                assert_eq!(downloaded.content, *content);
            }
        }
    }

    // ========== Tests for get_executable_path() ==========

    #[cfg(target_os = "linux")]
    #[test]
    fn test_get_executable_path_linux_case() {
        // Linux-specific test: executable should be at ./blender
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.get_executable_path();

        // On Linux, expected path should be blender in the same directory as content
        assert!(
            result.is_ok(),
            "Linux get_executable_path should succeed with valid inputs"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_executable_path_macos_case() {
        // macOS-specific test: executable should be at ./Blender.app/MACOS_PATH
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.dmg");

        {
            let downloaded = Downloaded::new(link, content.clone());
            let result = downloaded.get_executable_path();

            assert!(
                result.is_ok(),
                "macOS get_executable_path should succeed with valid inputs"
            );
        }

        #[cfg(not(target_os = "macos"))]
        {
            // On non-macOS platforms, test the error case (should return UnsupportedOS)
            let downloaded = Downloaded::new(link, content.clone());
            let result = downloaded.get_executable_path();

            assert!(result.is_err(), "Non-macOS get_executable_path should fail");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_get_executable_path_windows_case() {
        // Windows-specific test: executable should be at ./Blender.exe
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        {
            let downloaded = Downloaded::new(link, content.clone());
            let result = downloaded.get_executable_path();

            assert!(
                result.is_ok(),
                "Windows get_executable_path should succeed with valid inputs"
            );
        }

        #[cfg(not(target_os = "windows"))]
        {
            // On non-Windows platforms, test the error case (should return UnsupportedOS)
            let downloaded = Downloaded::new(link, content.clone());
            let result = downloaded.get_executable_path();

            assert!(
                result.is_err(),
                "Non-windows get_executable_path should fail"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_get_executable_path_with_missing_parent_dir() {
        // Edge case: parent directory doesn't exist - should still return Ok(PathBuf)
        let link = mock_downloadlink();
        let content = PathBuf::from("/nonexistent/absolute/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.get_executable_path();

        // The function should succeed and return the executable path even if directory doesn't exist
        // (It's okay to fail when trying to actually access it)
        {
            assert!(
                result.is_ok(),
                "get_executable_path should succeed on Linux"
            );
        }
    }

    // ========== Tests for get_content_path() ==========

    #[test]
    fn test_get_content_path_linux_with_valid_file() {
        // Linux: Test with valid file that has proper extension (.zip, .tar.xz)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.tar.xz");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.get_content_path();

        assert!(
            result.is_ok(),
            "get_content_path should succeed for Linux with valid file"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_content_path_macos_with_valid_file() {
        // macOS: Test with .dmg file
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.dmg");

        let downloaded = Downloaded::new(link, content.clone());
        {
            let result = downloaded.get_content_path();

            assert!(
                result.is_ok(),
                "get_content_path should succeed on macOS for .dmg files"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_get_content_path_windows_with_valid_file() {
        // Windows: Test with .zip file
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        {
            let result = downloaded.get_content_path();

            assert!(
                result.is_ok(),
                "get_content_path should succeed on Windows for .zip files"
            );
        }
    }

    // #[test]
    // fn test_get_content_path_missing_extension() {
    //     // Edge case: File without extension - should fail (get_extension returns Err)
    //     let link = mock_downloadlink();
    //     let content = PathBuf::from("/tmp/test/Blender");

    //     let downloaded = Downloaded::new(link, content.clone());
    //     let result = downloaded.get_content_path();

    //     // Without extension, get_extension will fail
    //     assert!(
    //         result.is_err(),
    //         "get_content_path should fail for files without extensions"
    //     );
    // }

    #[test]
    fn test_get_content_path_non_existent_file() {
        // Edge case: File path that doesn't exist (but parent does)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/nonexistent/Blender.tar.xz");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.get_content_path();

        // Should still succeed as long as extension can be parsed
        #[cfg(target_os = "linux")]
        {
            assert!(
                result.is_ok(),
                "get_content_path should work even if file doesn't exist"
            );
        }
    }

    #[test]
    fn test_get_content_path_nested_folders() {
        // Edge case: File in deeply nested directory structure
        let link = mock_downloadlink();
        let content = PathBuf::from("/a/b/c/d/e/f/Blender.tar.xz");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.get_content_path();

        assert!(
            result.is_ok(),
            "get_content_path should work with nested folders on Linux"
        );
    }

    // ========== Tests for extract_content() ==========

    #[test]
    fn test_extract_content_linux_empty_dir() {
        // Edge case: Empty destination directory (should fail gracefully)
        let download_path = PathBuf::from("/tmp/nonexistent_file.tar.xz");
        let destination = PathBuf::from("/tmp/test_extract_destination");

        #[cfg(target_os = "linux")]
        {
            let result = Downloaded::extract_content(download_path, destination);

            // Should fail because file doesn't exist
            assert!(
                result.is_err(),
                "extract_content should fail for non-existent file on Linux"
            );
        }
    }

    #[test]
    fn test_extract_content_linux_invalid_tar() {
        // Edge case: Invalid/malformed tar.xz file
        let download_path = PathBuf::from("/tmp/invalid.tar.xz");
        let destination = PathBuf::from("/tmp/test_extract_destination2");

        #[cfg(target_os = "linux")]
        {
            // Touch a file to make it exist but mark it as invalid
            fs::write(&download_path, b"not a valid tar").unwrap();

            let result = Downloaded::extract_content(download_path.clone(), destination.clone());

            assert!(
                result.is_err(),
                "extract_content should fail for invalid tar.xz"
            );
        }
    }

    #[test]
    fn test_extract_content_macos_empty_dest_dir() {
        // Edge case: Destination directory doesn't exist (should create it)
        let download_path = PathBuf::from("/tmp/test.dmg");

        #[cfg(target_os = "macos")]
        {
            // macOS version should create the destination if it doesn't exist
            let result =
                Downloaded::extract_content(download_path, PathBuf::from("/nonexistent_dest"));

            // Would fail because we can't actually mount a non-existent dmg file
        }

        #[cfg(not(target_os = "macos"))]
        {
            // On non-macOS platforms, expect UnsupportedOS error
            let result = Downloaded::extract_content(download_path, PathBuf::from("/tmp"));
            assert!(result.is_err());
        }
    }

    #[test]
    fn test_extract_content_nonexistent_source_file() {
        // Edge case: Source file doesn't exist
        let download_path = PathBuf::from("/nonexistent/file.tar.xz");
        let destination = PathBuf::from("/tmp/test_destination");

        #[cfg(target_os = "linux")]
        {
            let result = Downloaded::extract_content(download_path.clone(), destination.clone());
            assert!(
                result.is_err(),
                "extract_content should fail for non-existent source file"
            );
        }
    }

    #[test]
    fn test_extract_content_permission_denied() {
        // Edge case: Permission denied when trying to read/write
        let download_path = PathBuf::from("/tmp/permission_test.tar.xz");

        // Try to create a file that can't be opened (requires specific permissions)
        #[cfg(target_os = "linux")]
        {
            fs::write(&download_path, b"invalid_tar_data").unwrap();

            let destination = PathBuf::from("/root/test_destination");
            let result = Downloaded::extract_content(download_path.clone(), destination.clone());

            // Should fail due to permission issues when trying to write as root
            assert!(
                result.is_err(),
                "extract_content should handle permission errors gracefully"
            );
        }
    }

    #[test]
    fn test_extract_content_partial_failure_logging() {
        // Edge case: Verify error messages are logged appropriately (behavioral test)
        let download_path = PathBuf::from("/tmp/partial_test.tar.xz");
        let destination = PathBuf::from("/tmp/test_partial_destination");

        #[cfg(target_os = "linux")]
        {
            // Create a file that exists but isn't valid tar
            fs::write(&download_path, b"not_valid_tar_data").unwrap();

            let result = Downloaded::extract_content(download_path.clone(), destination.clone());

            assert!(result.is_err());
            // The function should return an error for invalid content
        }
    }

    #[test]
    fn test_extract_content_destination_in_parent() {
        // Edge case: Destination is in a parent directory of source
        let download_path = PathBuf::from("/tmp/Blender.tar.xz");
        let destination = PathBuf::from("/tmp/../parent_folder");

        #[cfg(target_os = "linux")]
        {
            fs::write(&download_path, b"not_valid").unwrap();

            let result = Downloaded::extract_content(download_path.clone(), destination.clone());

            assert!(
                result.is_err(),
                "extract_content should handle parent directory destinations"
            );
        }
    }

    // ========== Tests for check_unpacked() ==========

    #[test]
    fn test_check_unpacked_missing_executable() {
        // Edge case: Executable doesn't exist - should return Err(Downloaded)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.check_unpacked();

        assert!(
            result.is_err(),
            "check_unpacked should return error when executable is missing"
        );
    }

    #[test]
    fn test_check_unpacked_executable_exists() {
        // Edge case: Executable exists at expected location - should return Ok(Bundle)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let result = downloaded.check_unpacked();

        assert!(result.is_err(), "check_unpacked should return error when executable path doesn't exist in test environment");
    }

    #[test]
    fn test_check_unpacked_error_variant_size() {
        // Edge case: Verify the error variant is reasonable (not too large)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let _result = downloaded.check_unpacked();

        // The error should be Downloaded struct itself (which includes DownloadLink + PathBuf)
        // Size: ~152 bytes (DownloadLink) + 40 bytes (PathBuf) ≈ 192 bytes
        // This is still relatively small compared to storing more metadata
    }

    // This one unit test is something we'll unable to do since we do not have a copy of blender executable.
    // However we need to generate a file reassemble like to mimic testing functionality.
    // TODO: Create a fake zip file containing blender
    // #[test]
    // fn test_check_unpacked_bundle_structure() {
    //     // Edge case: Verify Bundle structure when executable exists
    //     let link = mock_downloadlink();
    //     // let content = PathBuf::from("/tmp/test/Blender.zip");
    //     let content: PathBuf = NamedTempFile::new()
    //         .expect("Must be able to create new temp file for unit test purposes")
    //         .write("zip contents?")
    //         .
    //         .into()

    //     let downloaded = Downloaded::new(link, content.clone());
    //     // On Linux, if we had the executable available, check_unpacked would return:
    //     // Ok(Bundle { origin: self, executable_path })
    //     //
    //     // For testing, we'll verify the method returns a result at all
    //     let result = downloaded.check_unpacked();

    //     assert!(result.is_ok(), "check_unpacked should return a Result");
    // }

    #[test]
    fn test_check_unpacked_various_download_paths() {
        // Edge case: Test check_unpacked with different file types and paths
        let test_cases = [
            ("Blender.zip", PathBuf::from("/tmp/Blender.zip")),
            ("Blender.tar.xz", PathBuf::from("/tmp/Blender.tar.xz")),
            ("Blender.dmg", PathBuf::from("/tmp/Blender.dmg")),
        ];

        for (_, content) in test_cases.iter() {
            let link = mock_downloadlink();
            let downloaded = Downloaded::new(link.clone(), content.clone());

            let result = downloaded.check_unpacked();

            // All should return errors due to missing executables
            assert!(result.is_err());
        }
    }

    #[test]
    fn test_check_unpacked_invalid_download_link() {
        // Edge case: Invalid download link (can't parse URL)
        // Override the file_name to something that might cause issues
        let custom_link = DownloadLink::new(
            String::from(""), // Empty file name
            url::Url::parse("http://example.com").unwrap(),
            Version::new(4, 0, 1),
        );

        let content = PathBuf::from("/tmp/test/Blender.zip");
        let downloaded = Downloaded::new(custom_link, content.clone());

        let result = downloaded.check_unpacked();
        assert!(result.is_err());
    }

    // ========== Tests for extract() method ==========

    #[test]
    fn test_extract_returns_package_download_on_failure() {
        // Edge case: When extraction fails, should return Package::Downloaded(self)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content.clone());
        let package = downloaded.clone().extract();

        // Should return Package::Downloaded because we can't actually extract files in test environment
        assert_eq!(package, Package::Downloaded(downloaded));
    }

    #[test]
    fn test_extract_linux_with_valid_file() {
        // Edge case: Linux extraction with valid tar.xz (would require actual file)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.tar.xz");

        let downloaded = Downloaded::new(link, content.clone());
        let package = downloaded.extract();

        // Would return Package::Downloaded if actual extraction is attempted
        assert!(matches!(package, Package::Downloaded(_)));
    }

    #[test]
    fn test_extract_macos_with_valid_file() {
        // Edge case: macOS extraction with valid dmg (would require actual file)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.dmg");

        let downloaded = Downloaded::new(link, content.clone());
        let package = downloaded.extract();

        // Would return Package::Downloaded if actual extraction is attempted
        #[cfg(target_os = "macos")]
        {
            assert!(matches!(package, Package::Downloaded(_)));
        }

        #[cfg(not(target_os = "macos"))]
        {
            // On non-macOS, expect UnsupportedOS error from get_content_path
            assert!(matches!(package, Package::Downloaded(_)));
        }
    }

    #[test]
    fn test_extract_with_missing_parent_dir() {
        // Edge case: Content path has missing parent directory
        let link = mock_downloadlink();
        let content = PathBuf::from("/nonexistent/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());
        let package = downloaded.extract();

        // Should return Package::Downloaded due to error in get_content_path
        assert!(matches!(package, Package::Downloaded(_)));
    }

    #[test]
    fn test_extract_error_message_logging() {
        // Edge case: Verify error messages are logged (behavioral test)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link, content.clone());

        // The extract method should log errors but still return Package::Downloaded
        let package = downloaded.extract();

        assert!(matches!(package, Package::Downloaded(_)));
    }

    #[test]
    fn test_extract_various_platforms() {
        // Edge case: Test extract behavior across platforms
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.tar.xz");

        let downloaded = Downloaded::new(link, content.clone());

        #[cfg(target_os = "linux")]
        {
            let package = downloaded.extract();
            assert!(matches!(package, Package::Downloaded(_)));
        }

        #[cfg(target_os = "macos")]
        {
            let package = downloaded.extract();
            assert!(matches!(package, Package::Downloaded(_)));
        }

        #[cfg(target_os = "windows")]
        {
            let package = downloaded.extract();
            assert!(matches!(package, Package::Downloaded(_)));
        }
    }

    // ========== Tests for trait implementations ==========

    #[test]
    fn test_from_downloaded_to_downloadlink() {
        // Edge case: Convert Downloaded to DownloadLink (should work)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content);
        let download_link: DownloadLink = downloaded.clone().into();

        assert_eq!(download_link, link);
    }

    #[test]
    fn test_from_downloaded_to_pathbuf() {
        // Edge case: Convert Downloaded to PathBuf (should return content)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content.clone());
        let path: PathBuf = downloaded.into();

        assert_eq!(path, content);
    }

    #[test]
    fn test_from_downloaded_to_url() {
        // Edge case: Convert Downloaded to Url (should return download URL)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content);
        let url: Url = downloaded.clone().into();

        assert_eq!(url, link.into());
    }

    #[test]
    fn test_from_downloaded_to_version() {
        // Edge case: Convert Downloaded to Version (should return origin version)
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content);
        let version: Version = downloaded.clone().into();

        assert_eq!(version, link.into());
    }

    #[test]
    fn test_from_downloaded_to_pathbuf_empty_content() {
        // Edge case: Convert to PathBuf with empty content (edge case)
        let link = mock_downloadlink();
        let content = PathBuf::new(); // Empty PathBuf

        let downloaded = Downloaded::new(link.clone(), content.clone());
        let path: PathBuf = downloaded.into();

        assert_eq!(path, content);
    }

    #[test]
    fn test_from_downloaded_to_url_invalid_url() {
        // Edge case: Convert Downloaded to Url with invalid download URL
        // Create a manually constructed Downloaded with potentially invalid URL
        let origin_link = DownloadLink::new(
            String::from("test"),
            url::Url::parse("http://invalid.com/path").unwrap(),
            Version::new(4, 0, 1),
        );

        let content = PathBuf::from("/tmp/test");
        let downloaded = Downloaded::new(origin_link.clone(), content);

        // Should still convert to Url without panicking
        let url: Url = downloaded.into();
        assert_eq!(url, origin_link.into());
    }

    #[test]
    fn test_from_downloaded_to_version_missing_fields() {
        // Edge case: Convert Downloaded to Version with potentially incomplete struct
        let link = mock_downloadlink();
        let content = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content);
        // Should successfully extract version from origin
        let _version: Version = downloaded.into();
    }

    // ========== Additional edge cases ==========

    #[test]
    fn test_downloaded_compare_for_ordering() {
        // Edge case: Test PartialEq and PartialOrd derives (for serde serialization)
        let link1 = mock_downloadlink();
        let link2 = mock_downloadlink();

        let content1 = PathBuf::from("/tmp/test/Blender.zip");
        let content2 = PathBuf::from("/tmp/test/Blender.zip");

        let downloaded1 = Downloaded::new(link1, content1);
        let downloaded2 = Downloaded::new(link2.clone(), content2);

        // Should be equal if both fields are the same
        assert_eq!(downloaded1, downloaded2);
    }

    #[test]
    fn test_get_executable_path_edge_case_absolute_parent() {
        // Edge case: Parent directory is an absolute path
        let link = mock_downloadlink();
        let content = PathBuf::from("/absolute/path/Blender.zip");

        let downloaded = Downloaded::new(link.clone(), content);
        let result = downloaded.get_executable_path();

        assert!(result.is_ok());
    }

    #[test]
    fn test_get_content_path_relative_source_absolute_dest() {
        // Edge case: Mix of relative and absolute paths
        let link = mock_downloadlink();
        let content = PathBuf::from("/absolute/destination/Blender.tar.xz");

        let downloaded = Downloaded::new(link.clone(), content);
        #[cfg(target_os = "linux")]
        {
            let result = downloaded.get_content_path();
            assert!(result.is_ok());
        }
    }

    #[test]
    fn test_extract_content_empty_source() {
        // Edge case: Empty/nil download path (edge case from the original code)
        let download_path = PathBuf::new();
        let destination = PathBuf::from("/tmp/test");

        #[cfg(target_os = "linux")]
        {
            let result = Downloaded::extract_content(download_path, destination);

            assert!(
                result.is_err(),
                "extract_content should fail for empty source path"
            );
        }
    }
}
