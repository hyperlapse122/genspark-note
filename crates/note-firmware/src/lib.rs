//! Offline preflight for a user-selected SecondBrain Note firmware image.

use std::convert::Infallible;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, Prefix};

pub const GUIDE: &str = "docs/firmware.md";

#[derive(Debug)]
pub enum FirmwareError {
    PathRequired,
    NonLocalPath,
    ImageNotFound,
    ImageMetadata(io::Error),
    NotAFile,
    EmptyImage,
    TargetUnverified,
}

impl fmt::Display for FirmwareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::PathRequired => "Pass a local firmware image path.",
            Self::NonLocalPath => {
                "The image argument is a URL or network path. Pass a file on local disk."
            }
            Self::ImageNotFound => "The firmware image file was not found. Check the path.",
            Self::ImageMetadata(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                "Cannot access the firmware image path. Check file and directory permissions."
            }
            Self::ImageMetadata(_) => "Cannot inspect the firmware image path. Check the path.",
            Self::NotAFile => "The firmware image path must point to a regular file.",
            Self::EmptyImage => "The firmware image file is empty. Check your local copy.",
            Self::TargetUnverified => {
                "Firmware execution is unavailable. The image format and board profile are unverified."
            }
        };
        write!(f, "{message} See {GUIDE}.")
    }
}

impl Error for FirmwareError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ImageMetadata(error) => Some(error),
            _ => None,
        }
    }
}

/// Check file metadata without opening the image or starting an emulator.
/// No SecondBrain Note firmware image is currently eligible for execution.
pub fn preflight(image: &Path) -> Result<Infallible, FirmwareError> {
    if image.as_os_str().is_empty() {
        return Err(FirmwareError::PathRequired);
    }
    if is_non_local_path(image) {
        return Err(FirmwareError::NonLocalPath);
    }

    let metadata = fs::metadata(image).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => FirmwareError::ImageNotFound,
        _ => FirmwareError::ImageMetadata(error),
    })?;

    if !metadata.is_file() {
        return Err(FirmwareError::NotAFile);
    }
    if metadata.len() == 0 {
        return Err(FirmwareError::EmptyImage);
    }

    Err(FirmwareError::TargetUnverified)
}

fn is_non_local_path(path: &Path) -> bool {
    if let Some(Component::Prefix(prefix)) = path.components().next() {
        return !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_));
    }

    let text = path.as_os_str().to_string_lossy();
    text.starts_with("//")
        || text.starts_with(r"\\")
        || text.split_once("://").is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        })
}
