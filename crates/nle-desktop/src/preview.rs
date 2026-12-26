//! Shared egui texture cache for real engine preview frames.
//! Frames are rendered by `nle-core` and uploaded as unmultiplied RGBA textures; the texture is
//! only re-uploaded when the `(revision, frame, width, height, salt, source)` key changes.

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Ui};
use nle_core::RgbaImage;

/// Cache key passed by callers: `(revision, frame, salt, source_name)`.
pub type PreviewKey = (u64, i64, u64, &'static str);

#[derive(Default)]
pub struct PreviewTexture {
    key: Option<(u64, i64, u32, u32, u64, &'static str)>,
    texture: Option<TextureHandle>,
}

impl std::fmt::Debug for PreviewTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewTexture")
            .field("key", &self.key)
            .field("has_texture", &self.texture.is_some())
            .finish()
    }
}

impl PreviewTexture {
    /// Uploads `image` when the cache key changed and paints it letterboxed inside `rect`.
    pub fn paint_with_source(
        &mut self,
        ui: &Ui,
        rect: Rect,
        image: &RgbaImage,
        key: PreviewKey,
    ) {
        let (revision, frame, salt, source) = key;
        if image.width == 0 || image.height == 0 {
            return;
        }
        let expected = (image.width as usize)
            .saturating_mul(image.height as usize)
            .saturating_mul(4);
        if image.data.len() < expected {
            return;
        }
        let full_key = (revision, frame, image.width, image.height, salt, source);
        if self.key != Some(full_key) || self.texture.is_none() {
            let color = ColorImage::from_rgba_unmultiplied(
                [image.width as usize, image.height as usize],
                &image.data[..expected],
            );
            match &mut self.texture {
                Some(tex) => tex.set(color, TextureOptions::LINEAR),
                None => {
                    self.texture = Some(ui.ctx().load_texture(source, color, TextureOptions::LINEAR));
                }
            }
            self.key = Some(full_key);
        }
        if let Some(tex) = &self.texture {
            let fit = fit_rect(rect, image.width as f32 / image.height as f32);
            ui.painter().image(
                tex.id(),
                fit,
                Rect::from_min_max(Pos2::new(0.0_f32, 0.0_f32), Pos2::new(1.0_f32, 1.0_f32)),
                Color32::WHITE,
            );
        }
    }
}

/// Largest rect with `aspect` (w/h) centered inside `bounds`, leaving a 4px inset.
#[must_use]
pub fn fit_rect(bounds: Rect, aspect: f32) -> Rect {
    let inner = bounds.shrink(4.0_f32);
    if inner.width() <= 1.0_f32 || inner.height() <= 1.0_f32 {
        return bounds;
    }
    let aspect = if aspect.is_finite() && aspect > 0.0_f32 {
        aspect
    } else {
        16.0_f32 / 9.0_f32
    };
    let bound_aspect = inner.width() / inner.height();
    let (w, h) = if bound_aspect > aspect {
        (inner.height() * aspect, inner.height())
    } else {
        (inner.width(), inner.width() / aspect)
    };
    Rect::from_center_size(inner.center(), egui::Vec2::new(w, h))
}
