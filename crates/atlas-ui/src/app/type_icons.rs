//! GPU texture cache for the built-in, full-colour file and folder icons.
//!
//! Embedded PNGs are decoded once into straight-BGRA `RenderImage`s at several sizes, so
//! every view (element-painted or not) samples a texture close to its final pixel size.
//! Rows use a simplified drawing, the grid a detailed one.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use atlas_model::file_entry::FileKind;
use gpui::RenderImage;

use crate::assets::filetype_art;
use crate::icon_theme::MultiResIcon;
use crate::ui::icons::{file_type_icon_kind, FileTypeIcon};

type Textures = HashMap<FileTypeIcon, Arc<MultiResIcon>>;

#[derive(Clone)]
pub(crate) struct TypeIconCache {
    textures: Arc<RwLock<Textures>>,
    /// Transparent stand-in for the few milliseconds before the art is decoded.
    fallback: Arc<MultiResIcon>,
}

impl TypeIconCache {
    /// Return an empty handle immediately and decode the art on a background thread,
    /// calling `on_ready` once populated: no PNG work on the startup critical path.
    pub(crate) fn start_prewarm(on_ready: impl FnOnce() + Send + 'static) -> Self {
        let cache = Self {
            textures: Arc::default(),
            fallback: Arc::new(MultiResIcon::from_single(texture(
                1,
                image::RgbaImage::new(1, 1),
            ))),
        };
        let target = cache.textures.clone();
        let _ = std::thread::Builder::new()
            .name("atlas-type-icons".into())
            .spawn(move || {
                let decoded = decode_all_icons();
                *target
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = decoded;
                on_ready();
            });
        cache
    }

    pub(crate) fn for_entry(&self, kind: &FileKind, extension: Option<&str>) -> Arc<MultiResIcon> {
        self.get(file_type_icon_kind(kind, extension))
    }

    pub(crate) fn get(&self, icon: FileTypeIcon) -> Arc<MultiResIcon> {
        self.textures
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&icon)
            .unwrap_or(&self.fallback)
            .clone()
    }
}

fn decode_all_icons() -> Textures {
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 4);
    std::thread::scope(|scope| {
        let handles: Vec<_> = FileTypeIcon::ALL
            .chunks(FileTypeIcon::ALL.len().div_ceil(workers))
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|&kind| Some((kind, Arc::new(decode(kind)?))))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .flatten()
            .collect()
    })
}

fn decode(kind: FileTypeIcon) -> Option<MultiResIcon> {
    let load = |path: &str| {
        let mut art = image::load_from_memory(filetype_art(path)?)
            .ok()?
            .to_rgba8();
        // Premultiply before resampling so transparent pixels never bleed in.
        for px in art.pixels_mut() {
            let a = u16::from(px.0[3]);
            for channel in &mut px.0[..3] {
                *channel = ((u16::from(*channel) * a + 127) / 255) as u8;
            }
        }
        Some(art)
    };
    let (row, tile) = (load(kind.row_path())?, load(kind.path())?);
    let tier = |art: &image::RgbaImage, edge| {
        texture(
            edge,
            image::imageops::resize(art, edge, edge, image::imageops::FilterType::Lanczos3),
        )
    };
    Some(MultiResIcon {
        small: tier(&row, 32),
        medium: tier(&row, 64),
        large: tier(&tile, 128),
        full: tier(&tile, 256),
        huge: Some(tier(&tile, 512)),
    })
}

/// Premultiplied RGBA to the straight BGRA GPUI samples.
fn texture(edge: u32, mut art: image::RgbaImage) -> Arc<RenderImage> {
    for px in art.pixels_mut() {
        let [r, g, b, a] = px.0;
        if a > 0 {
            let straight = |v: u8| ((u16::from(v) * 255 / u16::from(a)).min(255)) as u8;
            px.0 = [straight(b), straight(g), straight(r), a];
        }
    }
    super::icon_loader::bleed_straight_edges(&mut art, edge as usize);
    Arc::new(RenderImage::new(vec![image::Frame::new(art)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_icon_decodes_at_every_size() {
        let textures = decode_all_icons();
        assert_eq!(textures.len(), FileTypeIcon::ALL.len());
        for icon in textures.values() {
            for (logical, edge) in [(16., 32), (40., 64), (96., 128), (128., 256), (256., 512)] {
                let size = icon.for_size_at_scale(logical, 1.).size(0);
                assert_eq!((size.width.0, size.height.0), (edge, edge));
            }
        }
    }
}
