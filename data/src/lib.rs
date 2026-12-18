use std::path::PathBuf;
pub mod liquidation;
pub mod panel {pub mod ladder;}
pub mod config {pub mod network;}
pub use config::network::{Network,TradeFetchMode};
pub fn intraday_start()->Option<exchange::UnixMs>{None}
static BUNDLE_DATA_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_bundle_data_root(path: PathBuf) -> Result<(), PathBuf> {
    BUNDLE_DATA_ROOT.set(path)
}

pub fn data_path(path_name: Option<&str>) -> PathBuf {
    let root = BUNDLE_DATA_ROOT
        .get()
        .cloned()
        .or_else(|| std::env::var_os("FLOWSURFACE_DATA_PATH").map(PathBuf::from))
        .unwrap_or_else(|| {
            dirs_next::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("flowsurface")
        });
    match path_name {
        Some(name) => root.join(name),
        None => root,
    }
}

