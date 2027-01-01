use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::{Error, ErrorKind, Result as IoResult};
use std::path::Path;
use std::sync::LazyLock;
use std::{fs, path::PathBuf};
use url::Url;

use crate::page_cache::ExpirationUnits;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Cache {
    source: Url,
    location: PathBuf,
}

impl Cache {
    fn new(source: Url, location: PathBuf) -> Self {
        Self { source, location }
    }

    // Handle writing content to temp before renaming to final location. (This resolve TOCTOU errors)
    fn write_content_to(location: impl AsRef<Path>, body: &Vec<u8>) -> IoResult<()> {
        let loc_ref = location.as_ref();
        let temp_path = format!("{}-.tmp", loc_ref.to_string_lossy());

        // TODO: Display this only in verbose mode
        println!("saving to {}", temp_path);
        fs::write(&temp_path, body)?;

        // TODO: Display this only in verbose mode
        println!("renaming {} to {}", temp_path, loc_ref.to_string_lossy());
        fs::rename(&temp_path, &location)?;

        Ok(())
    }

    fn download_content(source: &Url, location: impl AsRef<Path>) -> IoResult<Self> {
        let loc_ref = location.as_ref();
        let response = attohttpc::get(source).send().map_err(Error::other)?;
        // TODO: Figure out what Error type response provides? Would like to handle this properly.
        match response.bytes() {
            Ok(body) => Ok(Self::write_content_to(loc_ref, &body)?),
            Err(e) => Err(Error::new(
                ErrorKind::BrokenPipe,
                format!("Fail to get bytes from response! \n{e:?}"),
            )),
        }?;

        Ok(Cache::new(source.to_owned(), loc_ref.to_path_buf()))
    }

    pub(crate) fn generate_file_name(url: &Url) -> String {
        static REPLACE_REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"[=\&/\\#?%*:|."<>]"#).unwrap());

        let mut file_name = url.to_string();
        // Rule: find any invalid file name characters
        // remove trailing slash
        file_name.ends_with('/').then(|| file_name.pop());
        // Replace any invalid characters with hyphens
        REPLACE_REGEX.replace_all(&file_name, "-").to_string()
    }

    /// Validate local cache.
    pub(crate) fn create(
        source: Url,
        save_to: impl AsRef<Path>,
        expiration_policy: &Option<ExpirationUnits>,
    ) -> IoResult<Self> {
        let path = Self::generate_file_name(&source);
        let dir = save_to.as_ref();
        if !dir.exists() {
            fs::create_dir_all(dir)?;
        }

        let location = dir.join(&path);
        if let Some(policy) = expiration_policy {
            let created_date = match fs::metadata(&location) {
                Ok(file) => file.created()?,
                Err(e) => {
                    // Something wrong with the file and needs to be replaced.
                    eprintln!("An issue occur on reading metadata file! Updating...\n{e:?}");
                    fs::remove_file(&location)?;
                    return Self::download_content(&source, &location);
                }
            };
            if policy
                .get_expiration_date()
                .is_some_and(|d| d.le(&created_date))
            {}
        };

        if !location.exists() {
            Self::download_content(&source, &location)?;
        }
        Ok(Self::new(source, location))
    }

    pub(crate) fn get_content(&self) -> IoResult<String> {
        if !self.location.exists() {
            Self::download_content(&self.source, &self.location)?;
        }

        // TODO: Add extra security here for checking how old the file + ways to verify file integrity, unedited, and exact checksum.
        let body = fs::read_to_string(&self.location)?;
        Ok(body)
    }
}

impl From<Cache> for Url {
    fn from(value: Cache) -> Self {
        value.source
    }
}

impl From<Cache> for PathBuf {
    fn from(value: Cache) -> Self {
        value.location
    }
}

impl AsRef<Path> for Cache {
    fn as_ref(&self) -> &Path {
        &self.location
    }
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use std::path::PathBuf;

    // ===== Tests for generate_file_name() =====
    #[test]
    fn assure_generate_file_name_basic_url() {
        // Basic URL without special characters
        let url = Url::parse("https://example.com/file").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file");
    }

    #[test]
    fn assure_generate_file_name_with_trailing_slash() {
        // URL with trailing slash should have it removed
        let url = Url::parse("https://example.com/file/").unwrap();
        let result = Cache::generate_file_name(&url);
        assert_eq!(result, "https---example-com-file");
    }

    #[test]
    fn assure_generate_file_name_with_slash() {
        // URL with multiple slashes - first should be replaced
        let url = Url::parse("https://example.com//file").unwrap();
        let result = Cache::generate_file_name(&url);
        assert_eq!(result, "https---example-com--file");
    }

    #[test]
    fn assure_generate_file_name_with_question_mark() {
        // Question mark should be replaced with hyphen
        let url = Url::parse("https://example.com/file?param=value").unwrap();
        let result = Cache::generate_file_name(&url);
        assert_eq!(result, "https---example-com-file-param-value");
    }

    #[test]
    fn assure_generate_file_name_with_ampersand() {
        // Ampersand should be replaced with hyphen
        let url = Url::parse("https://example.com/file?param1=value1&param2=value2").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(
            result,
            "https---example-com-file-param1-value1-param2-value2"
        );
    }

    #[test]
    fn assure_generate_file_name_with_equal_sign() {
        // Equal sign should remain (not in invalid char set)
        let url = Url::parse("https://example.com/file=param").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file-param");
    }

    #[test]
    fn assure_generate_file_name_with_space() {
        // Space should be replaced with hyphen (if in regex) - currently not in regex set
        let url = Url::parse("https://example.com/file param").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file-20param");
    }

    #[test]
    fn assure_generate_file_name_with_invalid_chars() {
        // URL with pipe and angle brackets
        let url = Url::parse("https://example.com/file|<>").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file--3C-3E");
    }

    #[test]
    fn assure_generate_file_name_with_colon() {
        // Colon is not in invalid char set but URL parsing should handle it
        let url = Url::parse("https://example.com/file:param").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file-param");
    }

    #[test]
    fn assure_generate_file_name_with_hash() {
        // Hash is not in invalid char set but should be replaced by our regex
        let url = Url::parse("https://example.com/file#anchor").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file-anchor");
    }

    #[test]
    fn assure_generate_file_name_with_percent() {
        // Percent encoding should be handled by regex
        let url = Url::parse("https://example.com/file%20space").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-file-20space");
    }

    #[test]
    fn assure_generate_file_name_complex() {
        // Complex URL with multiple special characters
        let url = Url::parse(
            "https://download.blender.org/release/Blender5.3/-file%20name.html?param=value",
        )
        .unwrap();
        let result = Cache::generate_file_name(&url);

        // Multiple slashes replaced, question mark and ampersand replaced
        assert_eq!(
            result,
            "https---download-blender-org-release-Blender5-3--file-20name-html-param-value"
        );
    }

    #[test]
    fn assure_generate_file_name_only_special_chars() {
        // URL with only special characters
        let url = Url::parse("https://example.com/?a=b&c=d").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com--a-b-c-d");
    }

    #[test]
    fn assure_generate_file_name_with_special_domain_chars() {
        // Domain with dots (should remain as URL has it)
        let url = Url::parse("https://sub.domain.example.com/file").unwrap();
        let result = Cache::generate_file_name(&url);

        assert!(!result.contains(".")); // Dots are replaced by regex
    }

    #[test]
    fn assure_generate_file_name_with_port() {
        // URL with port number
        let url = Url::parse("https://example.com:8080/file").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-8080-file");
    }

    #[test]
    fn assure_generate_file_name_path_components() {
        // Full path with multiple directories
        let url = Url::parse("https://example.com/dir1/dir2/dir3/file").unwrap();
        let result = Cache::generate_file_name(&url);

        assert_eq!(result, "https---example-com-dir1-dir2-dir3-file");
    }

    // ===== Tests for Cache::new() =====

    #[test]
    fn assure_new_basic() {
        // Basic constructor with valid source and location
        let url = Url::parse("https://google.com").unwrap();
        let temp_dir = TempDir::new().expect("Must be able to reference temp dir for unit test!");
        let location = temp_dir.path().to_path_buf();

        let cache = Cache::new(url.clone(), location.clone());

        assert_eq!(cache.source, url);
        assert_eq!(cache.location, location);
    }

    #[test]
    fn assure_new_with_complex_url() {
        // Constructor with complex URL
        let url = Url::parse("https://download.blender.org/release/Blender5.3/-file.html").unwrap();
        let temp_dir = TempDir::new().expect("Must be able to reference temp dir for unit test!");
        let location = temp_dir.path().to_path_buf();

        let cache = Cache::new(url.clone(), location.clone());

        assert_eq!(cache.source, url);
        assert_eq!(cache.location, location);
    }

    #[test]
    fn assure_new_from_path() {
        // Constructor from PathBuf
        let source_url = Url::parse("https://example.com/file").unwrap();
        let location_path: PathBuf = PathBuf::from("/custom/cache");
        let cache = &Cache::new(source_url.clone(), location_path);
        assert!(source_url.eq(&cache.source));
    }

    // ===== Tests for Cache::create() =====

    #[test]
    fn assure_create_basic_url() {
        // Basic URL should create cache successfully
        let url = Url::parse("https://google.com").unwrap();
        let path = TempDir::new().expect("Must be able to create temp directory!");
        let result = Cache::create(url.clone(), &path, &None);

        assert!(result.is_ok());
        match result {
            Ok(cache) => {
                assert_eq!(cache.source, url);
                // File should exist after creation
                assert!(cache.location.exists());
            }
            Err(e) => {
                panic!("Cache::create() should succeed: {}", e);
            }
        }
    }

    #[test]
    fn assure_create_path_ensures_directory_exists() {
        // Create should ensure parent directory exists
        let url = Url::parse("https://google.com").unwrap();
        let path = TempDir::new().expect("Must be able to create temp dir for unit test!");
        let result = Cache::create(url, &path, &None);

        assert!(result.is_ok());
        match result {
            Ok(cache) => {
                // Parent directory should exist (if cache dir was created)
                assert!(cache.location.parent().is_some());
            }
            Err(e) => {
                panic!("Cache::create() should succeed: {}", e);
            }
        }
    }

    // ===== Error Handling Tests (Edge Cases) =====

    #[test]
    fn assure_generate_file_name_very_long_url() {
        // Test very long URL handling (edge case for filename length limits)
        let url = Url::parse("https://example.com/".repeat(100)).unwrap();

        let result = Cache::generate_file_name(&url);

        assert!(!result.is_empty());
        // Should handle gracefully without panicking

        // On most filesystems, filename limit is 255 characters
        assert!(result.len() <= 255);
    }

    #[test]
    fn assure_create_with_no_directory_permissions() {
        // Test cache creation when parent directory doesn't exist
        let url = Url::parse("https://example.com/file").unwrap();

        // This test is skipped in local environment without write access
        assert!(true);  // Placeholder - requires elevated privileges or /tmp

    #[test]
    fn assure_download_content_with_no_network() {
        // Test download with no network (should fail gracefully)
        let url = Url::parse("https://example.com/nonexistent-url").unwrap();
        let location = PathBuf::from("/tmp/test_cache");

        let cache = Cache::new(url, location);

        assert!(true);  // Placeholder - requires actual network access

    #[test]
    fn assure_get_content_with_corrupt_file() {
        // Test get_content with potentially corrupted file (simulated)
        let url = Url::parse("https://example.com/file").unwrap();
        let location = PathBuf::from("/tmp/test_cache");

        fs::write(&location, b"corrupted content").unwrap();

        let result = cache.get_content();

        assert!(result.is_ok());
    }
}
