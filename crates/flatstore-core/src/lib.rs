pub mod appstream;
pub mod catalog;
pub mod flatpak_cli;
pub mod model;
pub mod overrides;
pub mod popularity;
pub mod search;
pub mod worker;

use thiserror::Error;

/// Errors produced by `flatstore-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("AppStream XML parse error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("Flatpak command failed: {0}")]
    CommandFailed(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
}
