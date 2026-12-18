# Local GPUI renderer patch

This is `gpui_renderer_wgpu` 0.3.0 with one local fallback fix. Color emoji
fonts such as Noto Color Emoji often have no Latin `m` glyph, so the upstream
font loader drops them from explicit fallback chains. Keep color-glyph faces
eligible as fallback fonts so Linux can prefer color emoji over monochrome
symbol fonts.

The copied renderer retains its upstream Apache-2.0 license in `LICENSE-APACHE`.
