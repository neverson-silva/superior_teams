//! Pure geometry for the live meeting stage.
//!
//! This module deliberately has no GPUI or media dependencies. It receives the
//! logical-point viewport left by the window chrome and side panels, and emits
//! stable bounds for participant tiles and shared content.

const GALLERY_PADDING: f32 = 24.0;
const GALLERY_GAP: f32 = 12.0;
const GALLERY_MIN_TILE_WIDTH: f32 = 160.0;
const GALLERY_MIN_TILE_HEIGHT: f32 = 90.0;
const MIN_TILE_ASPECT: f32 = 4.0 / 3.0;
const PREFERRED_TILE_ASPECT: f32 = 16.0 / 9.0;

const PRESENTATION_GAP: f32 = 8.0;
const PRESENTATION_PADDING: f32 = 8.0;
const PRESENTATION_TILE_ASPECT: f32 = 1.55;
const PRESENTATION_TILE_MIN_WIDTH: f32 = 144.0;
const PRESENTATION_TILE_MAX_WIDTH: f32 = 320.0;
const PRESENTATION_STRIP_HEIGHT_RATIO: f32 = 0.19;
const PRESENTATION_STRIP_MIN_HEIGHT: f32 = 112.0;
const PRESENTATION_STRIP_MAX_HEIGHT: f32 = 320.0;
const PRESENTATION_STRIP_MAX_HEIGHT_RATIO: f32 = 0.22;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LayoutBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeetingLayoutMode {
    Gallery,
    Presentation { prefer_top_strip: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MeetingLayoutRequest {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub participant_count: usize,
    pub max_visible_participants: usize,
    pub mode: MeetingLayoutMode,
}

impl MeetingLayoutRequest {
    pub(crate) fn normalized(self) -> Self {
        Self {
            viewport_width: finite_non_negative(self.viewport_width),
            viewport_height: finite_non_negative(self.viewport_height),
            participant_count: self.participant_count,
            max_visible_participants: self.max_visible_participants,
            mode: self.mode,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedMeetingLayoutMode {
    Gallery,
    PresentationTop,
    PresentationRail,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeetingLayoutResult {
    pub mode: ResolvedMeetingLayoutMode,
    /// Bounds of the region that owns the participant tiles, relative to stage.
    pub participant_region: LayoutBounds,
    /// Shared content bounds, relative to stage, when presenting.
    pub shared_content: Option<LayoutBounds>,
    /// Tile bounds relative to `participant_region`.
    pub participant_tiles: Vec<LayoutBounds>,
    /// Extent of the scrollable participant content. Equals the region when no
    /// scrolling is needed.
    pub participant_content_width: f32,
    pub participant_content_height: f32,
    pub columns: usize,
    pub rows: usize,
    pub visible_count: usize,
    pub overflow_count: usize,
}

#[derive(Clone, Copy)]
struct GalleryCandidate {
    columns: usize,
    rows: usize,
    tile_width: f32,
    tile_height: f32,
    area: f64,
    balance_error: f64,
    aspect_error: f64,
}

pub(crate) fn solve_meeting_layout(request: MeetingLayoutRequest) -> MeetingLayoutResult {
    let request = request.normalized();
    match request.mode {
        MeetingLayoutMode::Gallery => solve_gallery(request),
        MeetingLayoutMode::Presentation { prefer_top_strip } => {
            solve_presentation(request, prefer_top_strip)
        }
    }
}

fn solve_gallery(request: MeetingLayoutRequest) -> MeetingLayoutResult {
    let width = request.viewport_width;
    let height = request.viewport_height;
    let participant_limit = request
        .participant_count
        .min(request.max_visible_participants);
    let available_width = (width - GALLERY_PADDING * 2.0).max(0.0);
    let available_height = (height - GALLERY_PADDING * 2.0).max(0.0);
    let mut best = None;
    let mut visible_count = 0;

    for candidate_count in (1..=participant_limit).rev() {
        best = best_gallery_candidate(candidate_count, available_width, available_height);
        if best.is_some() {
            visible_count = candidate_count;
            break;
        }
    }

    let mut participant_tiles = Vec::with_capacity(visible_count);
    let (columns, rows, content_width, content_height) = if let Some(candidate) = best {
        let total_height = candidate.rows as f32 * candidate.tile_height
            + GALLERY_GAP * candidate.rows.saturating_sub(1) as f32;
        let vertical_origin = GALLERY_PADDING + (available_height - total_height).max(0.0) / 2.0;

        for row in 0..candidate.rows {
            let first_index = row * candidate.columns;
            let row_count = (visible_count - first_index).min(candidate.columns);
            let row_width = row_count as f32 * candidate.tile_width
                + GALLERY_GAP * row_count.saturating_sub(1) as f32;
            let row_origin = GALLERY_PADDING + (available_width - row_width).max(0.0) / 2.0;

            for column in 0..row_count {
                participant_tiles.push(LayoutBounds {
                    x: row_origin + column as f32 * (candidate.tile_width + GALLERY_GAP),
                    y: vertical_origin + row as f32 * (candidate.tile_height + GALLERY_GAP),
                    width: candidate.tile_width,
                    height: candidate.tile_height,
                });
            }
        }

        (candidate.columns, candidate.rows, width, height)
    } else {
        (0, 0, width, height)
    };

    MeetingLayoutResult {
        mode: ResolvedMeetingLayoutMode::Gallery,
        participant_region: LayoutBounds {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        shared_content: None,
        participant_tiles,
        participant_content_width: content_width,
        participant_content_height: content_height,
        columns,
        rows,
        visible_count,
        overflow_count: request.participant_count.saturating_sub(visible_count),
    }
}

fn best_gallery_candidate(
    participant_count: usize,
    available_width: f32,
    available_height: f32,
) -> Option<GalleryCandidate> {
    if participant_count == 0 || available_width <= 0.0 || available_height <= 0.0 {
        return None;
    }

    let viewport_aspect = available_width / available_height;
    let target_columns = (participant_count as f32 * viewport_aspect).sqrt();
    let mut best: Option<GalleryCandidate> = None;

    for columns in 1..=participant_count {
        let rows = participant_count.div_ceil(columns);
        let cell_width = (available_width - GALLERY_GAP * columns.saturating_sub(1) as f32)
            .max(0.0)
            / columns as f32;
        let cell_height =
            (available_height - GALLERY_GAP * rows.saturating_sub(1) as f32).max(0.0) / rows as f32;
        if cell_width <= 0.0 || cell_height <= 0.0 {
            continue;
        }

        let aspect = (cell_width / cell_height).clamp(MIN_TILE_ASPECT, PREFERRED_TILE_ASPECT);
        let tile_width = cell_width.min(cell_height * aspect);
        let tile_height = tile_width / aspect;
        if tile_width + 0.001 < GALLERY_MIN_TILE_WIDTH
            || tile_height + 0.001 < GALLERY_MIN_TILE_HEIGHT
        {
            continue;
        }

        let candidate = GalleryCandidate {
            columns,
            rows,
            tile_width,
            tile_height,
            area: f64::from(tile_width) * f64::from(tile_height),
            balance_error: (columns as f64 - f64::from(target_columns)).abs(),
            aspect_error: (f64::from(aspect) / f64::from(PREFERRED_TILE_ASPECT))
                .ln()
                .abs(),
        };
        if best.is_none_or(|current| gallery_candidate_is_better(candidate, current)) {
            best = Some(candidate);
        }
    }

    best
}

fn gallery_candidate_is_better(candidate: GalleryCandidate, current: GalleryCandidate) -> bool {
    const SCORE_EPSILON: f64 = 0.01;
    if candidate.area > current.area + SCORE_EPSILON {
        return true;
    }
    if current.area > candidate.area + SCORE_EPSILON {
        return false;
    }
    if candidate.aspect_error + SCORE_EPSILON < current.aspect_error {
        return true;
    }
    if current.aspect_error + SCORE_EPSILON < candidate.aspect_error {
        return false;
    }
    if candidate.balance_error + SCORE_EPSILON < current.balance_error {
        return true;
    }
    if current.balance_error + SCORE_EPSILON < candidate.balance_error {
        return false;
    }
    candidate.columns < current.columns
}

fn solve_presentation(
    request: MeetingLayoutRequest,
    prefer_top_strip: bool,
) -> MeetingLayoutResult {
    let width = request.viewport_width;
    let height = request.viewport_height;
    let aspect = if height > 0.0 { width / height } else { 0.0 };
    let use_top_strip = prefer_top_strip || width < 720.0 || height <= 0.0 || aspect < 1.15;

    if use_top_strip {
        solve_presentation_top(request)
    } else {
        solve_presentation_rail(request)
    }
}

fn solve_presentation_top(request: MeetingLayoutRequest) -> MeetingLayoutResult {
    let width = request.viewport_width;
    let height = request.viewport_height;
    let strip_height = (height * PRESENTATION_STRIP_HEIGHT_RATIO)
        .clamp(PRESENTATION_STRIP_MIN_HEIGHT, PRESENTATION_STRIP_MAX_HEIGHT)
        .min(height * PRESENTATION_STRIP_MAX_HEIGHT_RATIO);
    let shared_y = (strip_height + PRESENTATION_GAP).min(height);
    let participant_region = LayoutBounds {
        x: 0.0,
        y: 0.0,
        width,
        height: strip_height,
    };
    let shared_content = LayoutBounds {
        x: 0.0,
        y: shared_y,
        width,
        height: (height - shared_y).max(0.0),
    };
    let requested_count = request
        .participant_count
        .min(request.max_visible_participants);
    let available_tile_height = (strip_height - PRESENTATION_PADDING * 2.0).max(0.0);
    let tile_width = (available_tile_height * PRESENTATION_TILE_ASPECT)
        .clamp(PRESENTATION_TILE_MIN_WIDTH, PRESENTATION_TILE_MAX_WIDTH)
        .min((width - PRESENTATION_PADDING * 2.0).max(0.0));
    let tile_width = tile_width.min(available_tile_height * PREFERRED_TILE_ASPECT);
    let tile_height = (tile_width / PRESENTATION_TILE_ASPECT)
        .min(available_tile_height)
        .min(tile_width / MIN_TILE_ASPECT);
    let visible_count = if tile_width > 0.0 && tile_height > 0.0 {
        requested_count
    } else {
        0
    };
    let total_tiles_width = visible_count as f32 * tile_width
        + PRESENTATION_GAP * visible_count.saturating_sub(1) as f32;
    let content_width = (total_tiles_width + PRESENTATION_PADDING * 2.0).max(width);
    let x_origin = if content_width <= width + 0.001 {
        (width - total_tiles_width).max(0.0) / 2.0
    } else {
        PRESENTATION_PADDING
    };
    let y_origin = (strip_height - tile_height).max(0.0) / 2.0;
    let participant_tiles = (0..visible_count)
        .map(|index| LayoutBounds {
            x: x_origin + index as f32 * (tile_width + PRESENTATION_GAP),
            y: y_origin,
            width: tile_width,
            height: tile_height,
        })
        .collect::<Vec<_>>();

    MeetingLayoutResult {
        mode: ResolvedMeetingLayoutMode::PresentationTop,
        participant_region,
        shared_content: Some(shared_content),
        participant_tiles,
        participant_content_width: content_width,
        participant_content_height: strip_height,
        columns: visible_count,
        rows: usize::from(visible_count > 0),
        visible_count,
        overflow_count: request.participant_count.saturating_sub(visible_count),
    }
}

fn solve_presentation_rail(request: MeetingLayoutRequest) -> MeetingLayoutResult {
    let width = request.viewport_width;
    let height = request.viewport_height;
    let desired_rail_width = (width * 0.23).clamp(208.0, 300.0);
    let rail_width = desired_rail_width.min((width - 320.0 - PRESENTATION_GAP).max(0.0));
    let shared_x = PRESENTATION_PADDING;
    let rail_x = (width - PRESENTATION_PADDING - rail_width).max(shared_x);
    let shared_content = LayoutBounds {
        x: shared_x,
        y: PRESENTATION_PADDING,
        width: (rail_x - PRESENTATION_GAP - shared_x).max(0.0),
        height: (height - PRESENTATION_PADDING * 2.0).max(0.0),
    };
    let participant_region = LayoutBounds {
        x: rail_x,
        y: PRESENTATION_PADDING,
        width: rail_width,
        height: (height - PRESENTATION_PADDING * 2.0).max(0.0),
    };
    let requested_count = request
        .participant_count
        .min(request.max_visible_participants);
    let tile_width = (rail_width - PRESENTATION_PADDING * 2.0)
        .max(0.0)
        .min(PRESENTATION_TILE_MAX_WIDTH);
    let tile_height = (tile_width / PRESENTATION_TILE_ASPECT)
        .min((participant_region.height - PRESENTATION_PADDING * 2.0).max(0.0))
        .min(tile_width / MIN_TILE_ASPECT);
    let tile_width = tile_width.min(tile_height * PREFERRED_TILE_ASPECT);
    let visible_count = if tile_width > 0.0 && tile_height > 0.0 {
        requested_count
    } else {
        0
    };
    let total_tiles_height = visible_count as f32 * tile_height
        + PRESENTATION_GAP * visible_count.saturating_sub(1) as f32;
    let content_height =
        (total_tiles_height + PRESENTATION_PADDING * 2.0).max(participant_region.height);
    let y_origin = if content_height <= participant_region.height + 0.001 {
        (participant_region.height - total_tiles_height).max(0.0) / 2.0
    } else {
        PRESENTATION_PADDING
    };
    let x_origin = (participant_region.width - tile_width).max(0.0) / 2.0;
    let participant_tiles = (0..visible_count)
        .map(|index| LayoutBounds {
            x: x_origin,
            y: y_origin + index as f32 * (tile_height + PRESENTATION_GAP),
            width: tile_width,
            height: tile_height,
        })
        .collect::<Vec<_>>();

    MeetingLayoutResult {
        mode: ResolvedMeetingLayoutMode::PresentationRail,
        participant_region,
        shared_content: Some(shared_content),
        participant_tiles,
        participant_content_width: participant_region.width,
        participant_content_height: content_height,
        columns: usize::from(visible_count > 0),
        rows: visible_count,
        visible_count,
        overflow_count: request.participant_count.saturating_sub(visible_count),
    }
}

fn finite_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LayoutBounds, MeetingLayoutMode, MeetingLayoutRequest, ResolvedMeetingLayoutMode,
        solve_meeting_layout,
    };

    const PARTICIPANT_COUNTS: &[usize] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 25, 49];
    const VIEWPORTS: &[(f32, f32)] = &[
        (640.0, 480.0),
        (800.0, 600.0),
        (1024.0, 768.0),
        (1280.0, 720.0),
        (1366.0, 768.0),
        (1440.0, 900.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (3440.0, 1440.0),
        (3840.0, 2160.0),
        (1080.0, 1920.0),
    ];

    fn gallery_request(width: f32, height: f32, count: usize) -> MeetingLayoutRequest {
        MeetingLayoutRequest {
            viewport_width: width,
            viewport_height: height,
            participant_count: count,
            max_visible_participants: count,
            mode: MeetingLayoutMode::Gallery,
        }
    }

    fn assert_inside(bounds: LayoutBounds, width: f32, height: f32) {
        assert!(bounds.x >= -0.001, "x={} is negative", bounds.x);
        assert!(bounds.y >= -0.001, "y={} is negative", bounds.y);
        assert!(bounds.width >= 0.0, "width={} is negative", bounds.width);
        assert!(bounds.height >= 0.0, "height={} is negative", bounds.height);
        assert!(bounds.x + bounds.width <= width + 0.01);
        assert!(bounds.y + bounds.height <= height + 0.01);
    }

    fn assert_non_overlapping(tiles: &[LayoutBounds]) {
        for (index, left) in tiles.iter().enumerate() {
            for right in tiles.iter().skip(index + 1) {
                let separated = left.x + left.width <= right.x + 0.01
                    || right.x + right.width <= left.x + 0.01
                    || left.y + left.height <= right.y + 0.01
                    || right.y + right.height <= left.y + 0.01;
                assert!(separated, "overlapping tiles: {left:?} and {right:?}");
            }
        }
    }

    #[test]
    fn gallery_solver_handles_requested_counts_and_resolutions() {
        for &(width, height) in VIEWPORTS {
            for &count in PARTICIPANT_COUNTS {
                let result = solve_meeting_layout(gallery_request(width, height, count));

                assert_eq!(result.mode, ResolvedMeetingLayoutMode::Gallery);
                assert_eq!(result.visible_count, result.participant_tiles.len());
                assert_eq!(result.visible_count + result.overflow_count, count);
                assert!(result.visible_count <= count);
                assert_non_overlapping(&result.participant_tiles);

                for tile in &result.participant_tiles {
                    assert_inside(*tile, width, height);
                    assert!(tile.width >= 160.0 - 0.01);
                    assert!(tile.height >= 90.0 - 0.01);
                    let aspect = tile.width / tile.height;
                    assert!((4.0 / 3.0 - 0.001..=16.0 / 9.0 + 0.001).contains(&aspect));
                }

                assert_eq!(
                    result,
                    solve_meeting_layout(gallery_request(width, height, count)),
                    "layout was not deterministic for {width}x{height}, count={count}"
                );
            }
        }
    }

    #[test]
    fn three_participants_choose_two_columns_and_center_the_last_row() {
        let result = solve_meeting_layout(gallery_request(1920.0, 1080.0, 3));

        assert_eq!(result.columns, 2);
        assert_eq!(result.rows, 2);
        assert_eq!(result.visible_count, 3);
        let first_row_center = (result.participant_tiles[0].x
            + result.participant_tiles[1].x
            + result.participant_tiles[1].width)
            / 2.0;
        let last_row_center =
            result.participant_tiles[2].x + result.participant_tiles[2].width / 2.0;
        assert!((first_row_center - 960.0).abs() < 0.01);
        assert!((last_row_center - 960.0).abs() < 0.01);
        let top = result
            .participant_tiles
            .iter()
            .map(|tile| tile.y)
            .fold(f32::INFINITY, f32::min);
        let bottom = result
            .participant_tiles
            .iter()
            .map(|tile| tile.y + tile.height)
            .fold(0.0, f32::max);
        assert!(((top + bottom) / 2.0 - 540.0).abs() < 0.01);
    }

    #[test]
    fn gallery_uses_the_narrower_viewport_when_a_sidebar_is_open() {
        let full_stage = solve_meeting_layout(gallery_request(1920.0, 960.0, 3));
        let stage_with_sidebar = solve_meeting_layout(gallery_request(1544.0, 960.0, 3));

        assert_eq!(full_stage.columns, 2);
        assert_eq!(stage_with_sidebar.columns, 2);
        assert!(
            stage_with_sidebar.participant_tiles[0].width < full_stage.participant_tiles[0].width
        );
        assert_eq!(stage_with_sidebar.overflow_count, 0);
    }

    #[test]
    fn ultrawide_viewport_can_choose_a_different_gallery_grid() {
        let standard = solve_meeting_layout(gallery_request(1920.0, 1080.0, 3));
        let ultrawide = solve_meeting_layout(gallery_request(3440.0, 1440.0, 3));

        assert_eq!(standard.columns, 2);
        assert_eq!(ultrawide.columns, 3);
        assert_ne!(standard.columns, ultrawide.columns);
    }

    #[test]
    fn small_or_unavailable_viewports_report_hidden_participants_without_invalid_bounds() {
        for (width, height) in [(0.0, 0.0), (12.0, 20.0), (f32::NAN, f32::INFINITY)] {
            let result = solve_meeting_layout(gallery_request(width, height, 49));
            assert_eq!(result.visible_count + result.overflow_count, 49);
            assert!(result.participant_tiles.is_empty());
        }
    }

    #[test]
    fn gallery_reports_preference_overflow() {
        let mut request = gallery_request(1920.0, 1080.0, 25);
        request.max_visible_participants = 16;

        let result = solve_meeting_layout(request);

        assert_eq!(result.visible_count, 16);
        assert_eq!(result.overflow_count, 9);
    }

    #[test]
    fn presentation_top_keeps_shared_content_primary_and_thumbnails_adaptive() {
        let result = solve_meeting_layout(MeetingLayoutRequest {
            viewport_width: 1920.0,
            viewport_height: 1080.0,
            participant_count: 6,
            max_visible_participants: 16,
            mode: MeetingLayoutMode::Presentation {
                prefer_top_strip: true,
            },
        });

        assert_eq!(result.mode, ResolvedMeetingLayoutMode::PresentationTop);
        assert_eq!(result.visible_count, 6);
        let share = result.shared_content.unwrap();
        assert_inside(share, 1920.0, 1080.0);
        assert!(share.height > 0.0);
        assert!(result.participant_region.height / 1080.0 <= 0.22);
        assert!(result.participant_region.height / 1080.0 >= 0.15);
        for tile in &result.participant_tiles {
            assert_inside(
                *tile,
                result.participant_content_width,
                result.participant_content_height,
            );
            let aspect = tile.width / tile.height;
            assert!((4.0 / 3.0 - 0.001..=16.0 / 9.0 + 0.001).contains(&aspect));
        }
    }

    #[test]
    fn presentation_rail_is_used_for_wide_viewports_and_top_strip_for_portrait() {
        let rail = solve_meeting_layout(MeetingLayoutRequest {
            viewport_width: 1920.0,
            viewport_height: 1080.0,
            participant_count: 6,
            max_visible_participants: 16,
            mode: MeetingLayoutMode::Presentation {
                prefer_top_strip: false,
            },
        });
        let portrait = solve_meeting_layout(MeetingLayoutRequest {
            viewport_width: 1080.0,
            viewport_height: 1920.0,
            participant_count: 6,
            max_visible_participants: 16,
            mode: MeetingLayoutMode::Presentation {
                prefer_top_strip: false,
            },
        });

        assert_eq!(rail.mode, ResolvedMeetingLayoutMode::PresentationRail);
        assert_eq!(portrait.mode, ResolvedMeetingLayoutMode::PresentationTop);
        let rail_share = rail.shared_content.unwrap();
        let portrait_share = portrait.shared_content.unwrap();
        assert_inside(rail_share, 1920.0, 1080.0);
        assert_inside(portrait_share, 1080.0, 1920.0);
        assert!(rail_share.width > 0.0);
        assert!(portrait_share.height > 0.0);
        assert_non_overlapping(&rail.participant_tiles);
        for tile in &rail.participant_tiles {
            assert_inside(
                *tile,
                rail.participant_content_width,
                rail.participant_content_height,
            );
            let aspect = tile.width / tile.height;
            assert!((4.0 / 3.0 - 0.001..=16.0 / 9.0 + 0.001).contains(&aspect));
        }
    }

    #[test]
    fn presentation_on_an_unavailable_viewport_reports_all_participants_as_overflow() {
        let result = solve_meeting_layout(MeetingLayoutRequest {
            viewport_width: 0.0,
            viewport_height: 0.0,
            participant_count: 6,
            max_visible_participants: 16,
            mode: MeetingLayoutMode::Presentation {
                prefer_top_strip: true,
            },
        });

        assert_eq!(result.visible_count, 0);
        assert_eq!(result.overflow_count, 6);
        assert!(result.participant_tiles.is_empty());
    }
}
