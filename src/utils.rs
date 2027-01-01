use crate::blender::BlenderConfig;
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
use std::env::consts::ARCH;
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
use std::env::consts::OS;
#[cfg(feature = "manager")]
use std::sync::OnceLock;
use std::{env, path::PathBuf};
use std::{
    fs,
    io::{Error as IoError, ErrorKind, Result as IoResult},
};

static LOG_ERRORS: OnceLock<bool> = OnceLock::new();

#[cfg(feature = "manager")]
static EXT: OnceLock<String> = OnceLock::new();
#[cfg(feature = "manager")]
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
static ARCH: OnceLock<String> = OnceLock::new();

/// Fetch the configuration path for blender.
/// This is used to store temporary files and configuration files for blender.
/// TODO: Consider loading this from user preferences?
pub fn get_config_folder_path() -> IoResult<PathBuf> {
    Ok(dirs::config_dir()
        .ok_or(IoError::new(
            ErrorKind::NotFound,
            "Unable to find config directory!".to_owned(),
        ))?
        .join("BlendFarm"))
}

pub fn get_blend_config_default_location() -> IoResult<PathBuf> {
    Ok(self::get_config_folder_path()?.join("BlenderManager.json"))
}

// I want this utilities to be only available under feature request.
// This util requires additional library support to provide exact unified blender config location.
pub fn get_blend_config_from_local() -> IoResult<BlenderConfig> {
    let config_path = self::get_blend_config_default_location()?;
    let data = fs::read(config_path)?;
    Ok(serde_json::from_slice::<BlenderConfig>(&data)?)
}

#[cfg(feature = "manager")]
#[cfg(target_os = "linux")]
const COMPRESSION_EXTENSION: &str = "tar.xz";

#[cfg(feature = "manager")]
#[cfg(target_os = "windows")]
const COMPRESSION_EXTENSION: &str = "zip";

#[cfg(feature = "manager")]
#[cfg(target_os = "macos")]
const COMPRESSION_EXTENSION: &str = "dmg";

/// Return extension matching to the current operating system. Windows(zip), Linux(tar.xz), or MacOS(dmg)
/// This will return extension name without the initial period. Any period is treated as extension of extension (e.g. tar.xz)
#[inline]
#[cfg(feature = "manager")]
pub(crate) fn get_extension() -> Result<&'static str, &'static str> {
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    return Err(OS);
    Ok(EXT.get_or_init(|| COMPRESSION_EXTENSION.to_owned()))
}

#[cfg(feature = "manager")]
#[cfg(target_arch = "x86_64")]
const TARGET_ARCH: &str = "x64";
#[cfg(feature = "manager")]
#[cfg(target_arch = "aarch64")]
const TARGET_ARCH: &str = "arm64";

/// Fetch Valid architecture. "x64" or "arm64"(apple silicon) are the currently valid arch available
#[inline]
#[cfg(feature = "manager")]
pub(crate) fn get_valid_arch() -> Result<&'static str, &'static str> {
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    return Err(ARCH);
    Ok(ARCH.get_or_init(|| TARGET_ARCH.to_owned()))
}

// could we use this as some sort of macro or omit at compile time?
pub(crate) fn log_errors() -> bool {
    LOG_ERRORS
        .get_or_init(|| {
            env::var("DEBUG")
                .map(|v| !v.trim().is_empty())
                .unwrap_or_default()
        })
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assure_get_blend_config_from_local_succeed() {
        let default_blend_config = get_blend_config_from_local();
        assert!(default_blend_config.is_ok());
    }

    #[test]
    #[cfg(feature = "manager")]
    fn assure_get_valid_arch_succeed() {
        let arch = get_valid_arch();
        assert!(arch.is_ok());

        // TODO: Find out how to generate an error?
    }

    #[test]
    #[cfg(feature = "manager")]
    fn assure_get_valid_ext_succeed() {
        let ext = get_extension();
        assert!(ext.is_ok());

        // TODO: Find out how to generate an error?
    }
}
