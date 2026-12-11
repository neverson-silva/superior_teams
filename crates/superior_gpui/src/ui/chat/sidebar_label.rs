use gpui::{
    FontWeight, IntoElement, LineLayout, SharedString, TextAlign, TextRun, canvas, prelude::*, px,
    rgb,
};
use std::sync::Arc;

/// GPUI's text style has no tracking property. Keep GPUI's platform font,
/// shaping and paint path, adjusting only the advances of its glyph clusters.
pub(super) fn label(text: SharedString, color: u32, size: f32, tracking: f32) -> impl IntoElement {
    label_with_weight(text, color, size, tracking, FontWeight::SEMIBOLD)
}

pub(crate) fn label_with_weight(
    text: SharedString,
    color: u32,
    size: f32,
    tracking: f32,
    weight: FontWeight,
) -> impl IntoElement {
    let size = px(size);
    let tracking = px(tracking);
    canvas(
        move |bounds, window, _| {
            let text_system = window.text_system();
            let mut font = window.text_style().font();
            font.weight = weight;
            let shape = |text: SharedString| {
                let mut line = text_system.shape_line(
                    text.clone(),
                    size,
                    &[TextRun {
                        len: text.len(),
                        font: font.clone(),
                        color: rgb(color).into(),
                        ..Default::default()
                    }],
                    None,
                );
                let mut last_index = None;
                let mut offset = px(0.);
                let runs = line
                    .runs
                    .iter()
                    .map(|run| gpui::ShapedRun {
                        font_id: run.font_id,
                        glyphs: run
                            .glyphs
                            .iter()
                            .cloned()
                            .map(|mut glyph| {
                                if last_index.is_some_and(|index| index != glyph.index) {
                                    offset += tracking;
                                }
                                last_index = Some(glyph.index);
                                glyph.position.x += offset;
                                glyph
                            })
                            .collect(),
                    })
                    .collect();
                *line = Arc::new(LineLayout {
                    font_size: line.font_size,
                    width: line.width() + offset,
                    ascent: line.ascent,
                    descent: line.descent,
                    len: line.len(),
                    runs,
                });
                line
            };

            let text = if text.contains('\n') {
                SharedString::from(text.replace('\n', " "))
            } else {
                text
            };
            let line = shape(text.clone());
            if line.width() <= bounds.size.width {
                return Some(line);
            }
            let ellipsis = shape("…".into());
            if ellipsis.width() > bounds.size.width {
                return None;
            }
            let end = line
                .index_for_x((bounds.size.width - ellipsis.width() - tracking).max(px(0.)))
                .unwrap_or(0);
            let prefix = text.get(..end).unwrap_or("");
            let elided = shape(format!("{prefix}…").into());
            Some(if elided.width() <= bounds.size.width {
                elided
            } else {
                ellipsis
            })
        },
        |bounds, line, window, cx| {
            if let Some(line) = line {
                let _ = line.paint(
                    bounds.origin,
                    bounds.size.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        },
    )
    .size_full()
}
