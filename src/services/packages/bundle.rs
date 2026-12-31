use crate::{
    blender::{Blender, Idle},
    services::packages::{downloaded::Downloaded, package::PackageT, BlenderPath},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bundle {
    content: Downloaded,
    executable: PathBuf,
}

impl Bundle {
    pub(crate) fn new(content: Downloaded, executable: PathBuf) -> Self {
        Self {
            content,
            executable,
        }
    }
}

impl BlenderPath for Bundle {
    fn get_blender(&self) -> Option<Blender<Idle>> {
        Blender::from_executable(&self.executable).ok()
    }
}

impl PackageT for Bundle {
    fn get_version(&self) -> &semver::Version {
        self.content.get_version()
    }
}

impl From<Bundle> for Downloaded {
    fn from(value: Bundle) -> Self {
        value.content
    }
}

impl From<Bundle> for PathBuf {
    fn from(value: Bundle) -> Self {
        value.executable
    }
}

impl From<Bundle> for Url {
    fn from(value: Bundle) -> Self {
        value.content.into()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::services::packages::downloaded::tests::mock_downloaded;

    pub(crate) fn mock_bundle() -> Bundle {
        let download = mock_downloaded();
        let path = download.clone().into();
        Bundle::new(download, path)
    }

    #[test]
    fn assure_new_succeed() {
        let download = mock_downloaded();
        let executable = PathBuf::new();
        let bundle = Bundle::new(download.clone(), executable.clone());

        assert!(bundle.content.eq(&download));
        assert!(bundle.executable.eq(&executable));
    }

    #[test]
    fn assure_get_blender_succeed() {
        let bundle = mock_bundle();
        let result = bundle.get_blender();
        assert!(result.is_none());
    }

    #[test]
    fn assure_get_version_succeed() {
        let bundle = mock_bundle();
        let result = bundle.get_version();
        assert!(result.eq(bundle.get_version()));
    }
}
