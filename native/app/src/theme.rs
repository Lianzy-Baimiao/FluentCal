//! Core theme values (fluentcal_core::theme) into the Slint `Theme` global.

use crate::{DeskVars, Palette, ShadowImage, Theme};
use fluentcal_core::theme::{DeskStyle, Rgba, Tokens};
use slint::{Color, ComponentHandle, Global, Image, Rgba8Pixel, SharedPixelBuffer};
use std::sync::OnceLock;

/// A 10×2 / 2×10 px dashed-line tile (6 px solid white + 4 px transparent) for adjust-mode
/// DashedOutline. Tiled by Slint's Image instead of hundreds of dynamic Rectangle repeaters.
fn dash_tile(horizontal: bool) -> Image {
    let make = |w: u32, h: u32| {
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
        let slice = buf.make_mut_slice();
        for y in 0..h {
            for x in 0..w {
                let on = if horizontal { x < 6 } else { y < 6 };
                slice[(y * w + x) as usize] = if on {
                    Rgba8Pixel { r: 255, g: 255, b: 255, a: 255 }
                } else {
                    Rgba8Pixel { r: 0, g: 0, b: 0, a: 0 }
                };
            }
        }
        buf
    };
    if horizontal {
        static H: OnceLock<SharedPixelBuffer<Rgba8Pixel>> = OnceLock::new();
        Image::from_rgba8(H.get_or_init(|| make(10, 2)).clone())
    } else {
        static V: OnceLock<SharedPixelBuffer<Rgba8Pixel>> = OnceLock::new();
        Image::from_rgba8(V.get_or_init(|| make(2, 10)).clone())
    }
}

/// Straight-alpha RGBA to a Slint colour.
pub fn color(c: Rgba) -> Color {
    let c8 = |v: f64| v.clamp(0.0, 255.0).round() as u8;
    Color::from_argb_u8(c8(c.a * 255.0), c8(c.r), c8(c.g), c8(c.b))
}

macro_rules! palette {
    ($t:expr; $($f:ident,)*) => {
        Palette { $($f: color($t.$f),)* }
    };
}

pub fn palette(t: &Tokens) -> Palette {
    palette! { t;
        accent_fill, accent_fill_hover, accent_fill_pressed, accent_text, accent_text_secondary, text_on_accent,
        text_on_accent_secondary, attention, text_primary, text_secondary, text_tertiary, text_disabled,
        text_inverse, accent_fill_disabled, text_on_accent_disabled, control_fill, control_fill_hover, control_fill_pressed,
        control_fill_disabled, control_fill_input_active, control_alt_fill, control_alt_fill_hover, control_alt_fill_pressed, control_strong_fill,
        control_strong_fill_disabled, control_solid_fill, control_stroke, control_stroke_secondary, control_strong_stroke, control_strong_stroke_disabled,
        elev_top, elev_bottom, accent_elev_top, accent_elev_bottom, subtle_fill_hover, subtle_fill_pressed,
        card_fill, card_fill_secondary, card_stroke, surface_stroke, surface_stroke_flyout, layer_fill,
        layer_fill_alt, solid_base, solid_secondary, solid_tertiary, solid_quarternary, flyout_fill,
        tooltip_fill, smoke, divider, focus_outer, focus_inner, success,
        caution, critical, info_bg, success_bg, caution_bg, critical_bg,
    }
}

pub fn desk_vars(d: &DeskStyle) -> DeskVars {
    DeskVars {
        bg: color(d.bg),
        radius: d.radius as f32,
        pad: d.pad as f32,
        stroke: color(d.stroke),
        panel_bg: color(d.panel_bg),
        cell_bg: color(d.cell_bg),
        cell_gap: d.cell_gap as f32,
        line_gap: d.line_gap as f32,
        fs: d.fs as f32,
        font_family: d.font_family.as_str().into(),
        text_color: color(d.text_color),
        text_secondary: color(d.text_secondary),
        text_tertiary: color(d.text_tertiary),
        outline_color: color(d.outline_color),
        outline_width: d.outline_width as f32,
        outline_on: d.outline_on,
        today_border: color(d.today_border),
        today_border_width: d.today_border_width as f32,
        today_fill: color(d.today_fill),
        today_text: color(d.today_text),
        rest_tint: color(d.rest_tint),
        holiday_text: color(d.holiday_text),
        term_text: color(d.term_text),
        glow: d.outline_on,
        glow_color: color(d.outline_color.with_alpha(if d.outline_color.r < 128.0 { 0.85 } else { 0.9 })),
    }
}

/// What a window's Theme global shows.
pub struct Look<'a> {
    pub tokens: &'a Tokens,
    pub desk: &'a DeskStyle,
    pub reduce_motion: bool,
    /// Windows 11 fonts (Segoe UI Variable, Segoe Fluent Icons); Windows 10 has the older ones.
    pub win11: bool,
    pub scale: f32,
}

/// Sets the Theme global of one window (each window has its own copy of Slint globals).
pub fn apply<'a, C>(window: &'a C, look: &Look)
where
    C: ComponentHandle,
    Theme<'a>: Global<'a, C>,
{
    let g = window.global::<Theme>();
    g.set_dark(look.tokens.dark);
    g.set_c(palette(look.tokens));
    g.set_reduce_motion(look.reduce_motion);
    if !look.win11 {
        g.set_font_ui("Segoe UI".into());
        g.set_font_display("Segoe UI".into());
        g.set_font_icon("Segoe MDL2 Assets".into());
    }
    let mut desk = desk_vars(look.desk);
    desk.font_family = match look.desk.font_family.as_str() {
        "segoe-variable" => "Segoe UI Variable Text".into(),
        "segoe" => "Segoe UI".into(),
        "yahei-ui" => "Microsoft YaHei UI".into(),
        "yahei" => "Microsoft YaHei".into(),
        "arial" => "Arial".into(),
        _ => g.get_font_ui(),
    };
    g.set_desk(desk);
    let sh = |layers: &[fluentcal_core::theme::Shadow], radius: f64| -> ShadowImage {
        crate::shadow::render(layers, radius, look.scale)
    };
    g.set_shadow_desk(sh(&look.desk.shadow, look.desk.radius));
    g.set_shadow_flyout(sh(&look.tokens.shadow_flyout, 8.0));
    g.set_shadow_tooltip(sh(&look.tokens.shadow_tooltip, 4.0));
    g.set_shadow_dialog(sh(&look.tokens.shadow_dialog, 8.0));
    g.set_dash_h(dash_tile(true));
    g.set_dash_v(dash_tile(false));
}
