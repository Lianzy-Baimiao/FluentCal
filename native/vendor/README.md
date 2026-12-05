# vendor/

`i-slint-renderer-software`: Slint 1.18.1's software renderer with changes marked
"FluentCal patch" in `lib.rs` and `fonts/vectorfont.rs`: glyph outlines are hinted (`.hint(true)` on the
swash scaler). 0.2 rendered text with DirectWrite in WebView2, which hints UI text; unhinted
glyphs look lighter and blurrier at 100–150 % scaling (measured with scripts/parity.mjs at 125 %).
Glyph advances are unchanged, so text layout is the same as with the original crate.
The renderer also honors fontique's faux italic angle for fonts without a native italic
face, including Segoe UI Variable Text and Microsoft YaHei UI. The angle shears the hinted
outline before rasterization and is included in the glyph cache key, so upright and italic
text cannot reuse each other's bitmaps. Existing variation coordinates, sub-pixel placement,
coverage gamma and contrast remain intact. Native italic faces are not sheared again.
On Windows, run `cargo test --locked -p i-slint-renderer-software faux_italic -- --nocapture`
to verify the changed outline, rightward slant, and separate upright/italic cache entries.

Used through `[patch.crates-io]` in ../Cargo.toml. When updating Slint, copy the new version of
the crate here and re-apply the patch. License: as upstream (see LICENSES/, the files keep
their notices); FluentCal uses Slint under the Royalty-free license, which needs the AboutSlint
widget in the About page.

`winit`: winit 0.30.13 (the version Slint 1.18.1 uses) with winit PR #4341 backported, as tested
in https://github.com/rust-windowing/winit/issues/4600 (marked "FluentCal patch" in
`src/platform_impl/windows/event_loop.rs`; also `util.rs` and `dark_mode.rs`). When a window is
dragged onto a screen with another scale, Windows 11 sends WM_DPICHANGED while the window is
still mostly on the old screen. 0.30.13 judged the suggested rectangle by the screen the window
was on and pushed it back there, so the scale flipped back and forth during the drag and the
size ran away (winit #4704, slint #11073). With the patch the window takes the rectangle
Windows suggests on Windows 11; Windows 10 (build < 22000) keeps the old code. The fix is in
winit 0.31. To check, run `cargo run --example
dpi_probe` with two side-by-side screens at different scales; it fails without the patch.

The Windows move/resize path in `window.rs` also packs the signed screen coordinates into
`WM_NCLBUTTONDOWN` by value instead of posting the address of a local `POINTS`. When upgrading
winit, verify both this and the mixed-DPI behavior before removing the vendored copy.
The `WM_PAINT` path in `event_loop.rs` also preserves the invalid client rectangle when
`UpdateWindow` sends a paint during an application callback. winit defers that redraw and
`DefWindowProcW` validates the rectangle before the renderer can see it; re-invalidating the
same rectangle keeps the later software presentation aware of the lost pixels. Internal
redraws without client damage keep their existing behavior.
License: Apache-2.0, as upstream (LICENSE).

`i-slint-backend-winit`: Slint 1.18.1, copied from the pinned crates.io package with a
Windows software presentation fix in `renderer/sw.rs` (marked "FluentCal patch").
The software back buffer stays valid when Windows invalidates the displayed client area,
including after a display or session transition. An unchanged Slint scene then has no dirty
region, so upstream skips presentation or copies only the few controls that changed.
When `GetUpdateRect` reports client damage, present the complete existing buffer even when
Slint's dirty region is empty. Internal redraws still use the original damage optimization.
No other upstream source files are changed. Re-apply this patch when updating Slint and run
`cargo test -p fluentcal-native --test native_repaint -- --ignored --nocapture` on Windows.
That test uses a private desktop and replays lost client pixels through `InvalidateRect`,
then repeats with a synchronous `UpdateWindow` during an application callback.
It does not physically disconnect displays or lock the user's session.
License: as upstream (LICENSES/).
