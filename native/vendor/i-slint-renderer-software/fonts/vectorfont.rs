// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use core::num::NonZeroU16;

use alloc::rc::Rc;
use alloc::vec::Vec;
use skrifa::MetadataProvider;

use crate::PhysicalLength;
use crate::fixed::Fixed;
use i_slint_common::sharedfontique::fontique;
use i_slint_core::lengths::PhysicalPx;
use i_slint_core::textlayout::{Glyph, TextShaper};

use super::RenderableVectorGlyph;

// A length in font design space.
struct FontUnit;
type FontLength = euclid::Length<i32, FontUnit>;
type FontScaleFactor = euclid::Scale<f32, FontUnit, PhysicalPx>;

/// Number of horizontal sub-pixel positions a glyph can be placed at. The
/// shaper produces sub-pixel accurate pen positions, but glyph bitmaps live on
/// the integer pixel grid; rendering each glyph at the nearest 1/N pixel bin
/// (instead of snapping the pen to a whole pixel) keeps inter-glyph spacing
/// even. 4 bins (quarter-pixel) is enough to remove the visible unevenness at
/// UI text sizes while keeping the glyph cache small.
pub(crate) const SUBPIXEL_BIN_COUNT: i32 = 4;

/// Cache key includes blob id, font index, pixel size, glyph id, a hash of normalized
/// variation coordinates (so different variable font instances produce distinct cache
/// entries), the horizontal sub-pixel bin, and synthetic italic angle.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    /// Font blob id.
    font_blob_id: u64,
    /// Font index within the blob.
    font_index: u32,
    /// Rendered pixel size.
    pixel_size: PhysicalLength,
    /// Glyph id.
    glyph_id: core::num::NonZeroU16,
    /// Hash of the normalized variation coordinates.
    coords_hash: u64,
    /// Horizontal sub-pixel bin.
    subpixel_bin: u8,
    /// FluentCal patch: coverage correction class (see `coverage_class`).
    coverage: u8,
    /// FluentCal patch: bits of the synthetic italic angle, separate from upright glyphs.
    synthetic_italic: u32,
}

/// FluentCal patch: text colour luminance class for the coverage correction, 0..=8.
pub fn coverage_class(color: i_slint_core::Color) -> u8 {
    let l = (0.2126 * color.red() as f32 + 0.7152 * color.green() as f32 + 0.0722 * color.blue() as f32) / 255.0;
    (l * 8.0).round().clamp(0.0, 8.0) as u8
}

/// Gamma 2.2 and contrast 1.0 match WebView2's text weight within a few per cent for dark and
/// light text (measured at 125 %, scripts/parity.mjs); the variables are for re-measuring.
fn coverage_params() -> (f32, f32) {
    static P: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        let num = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        (num("SLINT_GLYPH_GAMMA", 2.2), num("SLINT_GLYPH_CONTRAST", 1.0))
    })
}

/// FluentCal patch: Skia's mask gamma correction (SkTMaskGamma_build_correcting_lut), which
/// Chromium applies to glyph coverage: blending looks as if done in linear light with
/// `gamma`, plus a contrast boost that fades out for light text. Without it, light text on
/// dark bars looks thinner than in WebView2.
fn coverage_lut(class: u8) -> [u8; 256] {
    let (gamma, contrast) = coverage_params();
    let src = class as f32 / 8.0;
    let dst = 1.0 - src;
    let (lin_src, lin_dst) = (src.powf(gamma), dst.powf(gamma));
    let c = contrast * lin_dst;
    let mut t = [0u8; 256];
    for (i, v) in t.iter_mut().enumerate() {
        let raw = i as f32 / 255.0;
        let a = raw + (1.0 - raw) * c * raw;
        let r = if (src - dst).abs() < 1.0 / 256.0 {
            a
        } else {
            let out = (lin_src * a + (1.0 - a) * lin_dst).powf(1.0 / gamma);
            (out - dst) / (src - dst)
        };
        *v = (r * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    t
}

struct RenderableGlyphWeightScale;

impl clru::WeightScale<GlyphCacheKey, RenderableVectorGlyph> for RenderableGlyphWeightScale {
    fn weight(&self, _: &GlyphCacheKey, value: &RenderableVectorGlyph) -> usize {
        value.alpha_map.len()
    }
}

type GlyphCache = clru::CLruCache<
    GlyphCacheKey,
    RenderableVectorGlyph,
    std::collections::hash_map::RandomState,
    RenderableGlyphWeightScale,
>;

i_slint_core::thread_local!(static GLYPH_CACHE: core::cell::RefCell<GlyphCache>  =
    core::cell::RefCell::new(
        clru::CLruCache::with_config(
            clru::CLruCacheConfig::new(core::num::NonZeroUsize::new(1024 * 1024).unwrap())
                .with_scale(RenderableGlyphWeightScale)
        )
    )
);

pub struct VectorFont {
    font_index: u32,
    font_blob: fontique::Blob<u8>,
    swash_key: swash::CacheKey,
    swash_offset: u32,
    ascender: PhysicalLength,
    descender: PhysicalLength,
    height: PhysicalLength,
    pixel_size: PhysicalLength,
    x_height: PhysicalLength,
    cap_height: PhysicalLength,
    /// Normalized variation coordinates (F2Dot14, fvar axis order) for variable font rendering.
    normalized_coords: Vec<i16>,
    /// Hash of normalized_coords for use in the glyph cache key.
    coords_hash: u64,
    /// FluentCal patch: faux italic angle in degrees, supplied by fontique.
    synthetic_italic: f32,
}

fn hash_coords(coords: &[i16]) -> u64 {
    use core::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    coords.hash(&mut hasher);
    hasher.finish()
}

impl VectorFont {
    fn swash_font_ref(&self) -> swash::FontRef<'_> {
        swash::FontRef {
            data: self.font_blob.data(),
            offset: self.swash_offset,
            key: self.swash_key,
        }
    }

    pub fn new(
        font: fontique::QueryFont,
        swash_key: swash::CacheKey,
        swash_offset: u32,
        pixel_size: PhysicalLength,
    ) -> Self {
        Self::new_from_blob_and_index(font.blob, font.index, swash_key, swash_offset, pixel_size)
            .with_synthetic_italic(font.synthesis.skew())
    }

    pub fn new_from_blob_and_index(
        font_blob: fontique::Blob<u8>,
        font_index: u32,
        swash_key: swash::CacheKey,
        swash_offset: u32,
        pixel_size: PhysicalLength,
    ) -> Self {
        Self::new_from_blob_and_index_with_coords(
            font_blob,
            font_index,
            swash_key,
            swash_offset,
            pixel_size,
            &[],
        )
    }

    pub fn new_from_blob_and_index_with_coords(
        font_blob: fontique::Blob<u8>,
        font_index: u32,
        swash_key: swash::CacheKey,
        swash_offset: u32,
        pixel_size: PhysicalLength,
        normalized_coords: &[i16],
    ) -> Self {
        let face = skrifa::FontRef::from_index(font_blob.data(), font_index).unwrap();

        let skrifa_coords: Vec<skrifa::instance::NormalizedCoord> = normalized_coords
            .iter()
            .map(|&c| skrifa::instance::NormalizedCoord::from_bits(c))
            .collect();
        let location = skrifa::instance::LocationRef::new(&skrifa_coords);

        let metrics = face.metrics(skrifa::instance::Size::unscaled(), location);

        let ascender = FontLength::new(metrics.ascent as _);
        let descender = FontLength::new(metrics.descent as _);
        let height = FontLength::new((metrics.ascent - metrics.descent) as _);
        let x_height = FontLength::new(metrics.x_height.unwrap_or_default() as _);
        let cap_height = FontLength::new(metrics.cap_height.unwrap_or_default() as _);
        let units_per_em = metrics.units_per_em;
        let scale = FontScaleFactor::new(pixel_size.get() as f32 / units_per_em as f32);
        let coords_hash = hash_coords(normalized_coords);
        Self {
            font_index,
            font_blob,
            swash_key,
            swash_offset,
            ascender: (ascender.cast() * scale).cast(),
            descender: (descender.cast() * scale).cast(),
            height: (height.cast() * scale).cast(),
            pixel_size,
            x_height: (x_height.cast() * scale).cast(),
            cap_height: (cap_height.cast() * scale).cast(),
            normalized_coords: normalized_coords.to_vec(),
            coords_hash,
            synthetic_italic: 0.0,
        }
    }

    /// FluentCal patch: preserve fontique's faux italic when the selected face has no
    /// native italic design. A real italic face or variable italic axis needs no skew.
    pub fn with_synthetic_italic(mut self, angle: Option<f32>) -> Self {
        self.synthetic_italic = angle.unwrap_or(0.0);
        self
    }

    pub fn render_vector_glyph(
        &self,
        glyph_id: core::num::NonZeroU16,
        subpixel_bin: u8,
        coverage: u8,
        slint_context: &i_slint_core::SlintContext,
    ) -> Option<RenderableVectorGlyph> {
        GLYPH_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();

            let cache_key = GlyphCacheKey {
                font_blob_id: self.font_blob.id(),
                font_index: self.font_index,
                pixel_size: self.pixel_size,
                glyph_id,
                coords_hash: self.coords_hash,
                subpixel_bin,
                coverage,
                synthetic_italic: self.synthetic_italic.to_bits(),
            };

            if let Some(entry) = cache.get(&cache_key) {
                return Some(entry.clone());
            }

            let subpixel_offset_x = subpixel_bin as f32 / SUBPIXEL_BIN_COUNT as f32;

            let glyph = {
                let font_ref = self.swash_font_ref();
                let mut ctx = slint_context.swash_scale_context().borrow_mut();
                let mut scaler = ctx
                    .builder(font_ref)
                    .size(self.pixel_size.get() as f32)
                    .normalized_coords(&self.normalized_coords)
                    // FluentCal patch: hinted outlines, like DirectWrite renders UI text in
                    // WebView2 (crisper and visibly heavier than unhinted ones at 100-150 %).
                    .hint(true)
                    .build();
                // FluentCal patch: shear the hinted outline, not the finished bitmap, so
                // sub-pixel positioning and coverage correction keep their existing behavior.
                let transform = (self.synthetic_italic != 0.0).then(|| {
                    swash::zeno::Transform::skew(
                        swash::zeno::Angle::from_degrees(self.synthetic_italic),
                        swash::zeno::Angle::ZERO,
                    )
                });
                let image = swash::scale::Render::new(&[swash::scale::Source::Outline])
                    .format(swash::zeno::Format::Alpha)
                    .offset(swash::zeno::Vector::new(subpixel_offset_x, 0.0))
                    .transform(transform)
                    .render(&mut scaler, glyph_id.get())?;

                let placement = image.placement;
                let lut = coverage_lut(coverage);
                let alpha_map: Rc<[u8]> = image.data.iter().map(|&a| lut[a as usize]).collect();

                Some(RenderableVectorGlyph {
                    x: Fixed::from_integer(placement.left),
                    y: Fixed::from_integer(placement.top - placement.height as i32),
                    width: PhysicalLength::new(placement.width.try_into().unwrap()),
                    height: PhysicalLength::new(placement.height.try_into().unwrap()),
                    alpha_map,
                    pixel_stride: placement.width.try_into().unwrap(),
                    glyph_origin_x: placement.left as f32,
                })
            };

            if let Some(ref glyph) = glyph {
                cache.put_with_weight(cache_key, glyph.clone()).ok();
            }
            glyph
        })
    }
}

impl TextShaper for VectorFont {
    type LengthPrimitive = i16;
    type Length = PhysicalLength;
    fn shape_text<GlyphStorage: core::iter::Extend<Glyph<PhysicalLength>>>(
        &self,
        text: &str,
        glyphs: &mut GlyphStorage,
    ) {
        let font_ref = self.swash_font_ref();
        let charmap = font_ref.charmap();
        let gm = font_ref.glyph_metrics(&[]);
        let metrics = font_ref.metrics(&[]);
        let scale = self.pixel_size.get() as f32 / metrics.units_per_em as f32;

        glyphs.extend(text.char_indices().map(|(byte_offset, char)| {
            let glyph_id = NonZeroU16::try_from(charmap.map(char)).ok();
            let x_advance = glyph_id.map_or_else(
                || self.pixel_size.get(),
                |id| (gm.advance_width(id.get()) * scale) as _,
            );

            Glyph {
                glyph_id,
                advance: PhysicalLength::new(x_advance),
                text_byte_offset: byte_offset,
                ..Default::default()
            }
        }));
    }

    fn glyph_for_char(&self, ch: char) -> Option<Glyph<PhysicalLength>> {
        let font_ref = self.swash_font_ref();
        let charmap = font_ref.charmap();
        let gm = font_ref.glyph_metrics(&[]);
        let metrics = font_ref.metrics(&[]);
        let scale = self.pixel_size.get() as f32 / metrics.units_per_em as f32;

        NonZeroU16::try_from(charmap.map(ch)).ok().map(|glyph_id| Glyph {
            glyph_id: Some(glyph_id),
            advance: PhysicalLength::new((gm.advance_width(glyph_id.get()) * scale) as _),
            ..Default::default()
        })
    }
}

impl i_slint_core::textlayout::FontMetrics<PhysicalLength> for VectorFont {
    fn ascent(&self) -> PhysicalLength {
        self.ascender
    }

    fn height(&self) -> PhysicalLength {
        self.height
    }

    fn descent(&self) -> PhysicalLength {
        self.descender
    }

    fn x_height(&self) -> PhysicalLength {
        self.x_height
    }

    fn cap_height(&self) -> PhysicalLength {
        self.cap_height
    }
}

impl super::GlyphRenderer for VectorFont {
    fn render_glyph(
        &self,
        glyph_id: core::num::NonZeroU16,
        slint_context: &i_slint_core::SlintContext,
    ) -> Option<super::RenderableGlyph> {
        self.render_vector_glyph(glyph_id, 0, 0, slint_context).map(|glyph| super::RenderableGlyph {
            x: glyph.x,
            y: glyph.y,
            width: glyph.width,
            height: glyph.height,
            alpha_map: glyph.alpha_map.into(),
            pixel_stride: glyph.pixel_stride,
            sdf: false,
        })
    }

    fn scale_delta(&self) -> super::Fixed<u16, 8> {
        super::Fixed::from_integer(1)
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use alloc::boxed::Box;

    #[test]
    fn faux_italic_changes_outlines_without_polluting_upright_cache() {
        use i_slint_core::platform::{Platform, PlatformError, WindowAdapter};

        struct GlyphPlatform;
        impl Platform for GlyphPlatform {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
                unreachable!("glyph rasterization does not create a window")
            }
        }

        // Segoe UI ships with Windows. Use its regular face so fontique must synthesize
        // the requested italic, as it does for FluentCal's Variable Text and CJK faces.
        let windows_dir = std::env::var_os("WINDIR").expect("Windows directory");
        let font_path = std::path::Path::new(&windows_dir).join("Fonts").join("segoeui.ttf");
        let blob: fontique::Blob<u8> = std::fs::read(font_path).expect("Segoe UI font").into();
        let info = fontique::FontInfo::from_source(
            fontique::SourceInfo::new(fontique::SourceId::new(), fontique::SourceKind::Memory(blob.clone())),
            0,
        ).unwrap();
        let synthesis = info.synthesis(info.width(), fontique::FontStyle::Italic, info.weight());
        assert!(synthesis.skew().is_some(), "regular font requires faux italic");
        let face = swash::FontRef::from_index(blob.data(), 0).unwrap();
        let glyph_id = NonZeroU16::new(face.charmap().map('H')).unwrap();
        let make_font = || VectorFont::new_from_blob_and_index(
            blob.clone(), 0, face.key, face.offset, PhysicalLength::new(32),
        );
        let plain = make_font();
        let italic = make_font().with_synthetic_italic(synthesis.skew());
        let context = i_slint_core::SlintContext::new(Box::new(GlyphPlatform));

        let upright = plain.render_vector_glyph(glyph_id, 0, 0, &context).unwrap();
        let slanted = italic.render_vector_glyph(glyph_id, 0, 0, &context).unwrap();
        assert_ne!(upright.alpha_map, slanted.alpha_map, "italic must change the rasterized glyph");
        assert!(slanted.width > upright.width, "inclined ink extends beyond the upright H");

        let band_center = |start: usize, end: usize| {
            let width = slanted.width.get() as usize;
            let (mut weighted_x, mut weight) = (0.0, 0.0);
            for y in start..end {
                for x in 0..width {
                    let alpha = slanted.alpha_map[y * width + x] as f64;
                    weighted_x += x as f64 * alpha;
                    weight += alpha;
                }
            }
            weighted_x / weight
        };
        let height = slanted.height.get() as usize;
        assert!(band_center(0, height / 3) > band_center(height * 2 / 3, height) + 1.0,
            "positive italic must lean right above the baseline");

        let upright_again = plain.render_vector_glyph(glyph_id, 0, 0, &context).unwrap();
        assert_eq!(upright.alpha_map, upright_again.alpha_map);
        assert_eq!(upright.width, upright_again.width);
        assert_eq!(upright.glyph_origin_x, upright_again.glyph_origin_x);
        let italic_again = italic.render_vector_glyph(glyph_id, 0, 0, &context).unwrap();
        assert_eq!(slanted.alpha_map, italic_again.alpha_map);
    }
}
