//! Optional native metadata, independent of the chosen content previewer.
use std::path::PathBuf;

pub async fn load(path: PathBuf) -> Vec<(String, String)> {
    tokio::task::spawn_blocking(move || {
        #[cfg(windows)]
        {
            atlas_win_space::metadata::extended_properties(&path)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Vec::new()
        }
    })
    .await
    .unwrap_or_default()
}
