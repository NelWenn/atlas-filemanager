//! Captures every main screen in light and dark (see `ui::preview_lab::shots`).
fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let directory = args
        .next()
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("usage: ui_shots <output directory> [scene…]"))?;
    atlas_ui::ui::preview_lab::shots::run(directory, args.collect())
}
