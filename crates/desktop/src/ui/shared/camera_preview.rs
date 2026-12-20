use std::sync::Arc;

use gpui::{AnyElement, ObjectFit, RenderImage, SharedString, div, img, prelude::*, px, rgb};

use crate::ui::assets::tinted_fluent_icon;
use crate::ui::i18n::{Locale, tr};
use crate::ui::meeting::CameraPreviewState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraPreviewStatus {
    Inactive,
    Starting,
    Active,
    PermissionDenied,
    DeviceUnavailable,
    DeviceBusy,
    Failed,
}

impl CameraPreviewStatus {
    pub fn from_backend(state: CameraPreviewState, issue: &str) -> Self {
        match state {
            CameraPreviewState::Off => Self::Inactive,
            CameraPreviewState::Requesting => Self::Starting,
            CameraPreviewState::Ready => Self::Active,
            CameraPreviewState::Error => {
                let normalized = issue.to_ascii_lowercase();
                if normalized == "camera_permission_denied"
                    || normalized.contains("not authorized")
                    || normalized.contains("permission")
                {
                    Self::PermissionDenied
                } else if normalized.contains("busy")
                    || normalized.contains("in use")
                    || normalized.contains("occupied")
                    || normalized.contains("sharing violation")
                    || normalized.contains("0x800700aa")
                    || normalized.contains("0x80070020")
                {
                    Self::DeviceBusy
                } else if normalized.contains("not found")
                    || normalized.contains("unavailable")
                    || normalized.contains("no camera")
                    || normalized.contains("no available camera")
                    || normalized.contains("disconnected")
                {
                    Self::DeviceUnavailable
                } else {
                    Self::Failed
                }
            }
        }
    }

    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::PermissionDenied | Self::DeviceUnavailable | Self::DeviceBusy | Self::Failed
        )
    }

    pub fn is_running(self) -> bool {
        matches!(self, Self::Starting | Self::Active)
    }
}

pub fn localized_camera_preview_issue(
    locale: Locale,
    status: CameraPreviewStatus,
    _raw_issue: &str,
) -> SharedString {
    match status {
        CameraPreviewStatus::PermissionDenied => tr(
            locale,
            "settings.devices.previewPermissionDenied",
            "O acesso à câmera foi negado. Confira as permissões do sistema e tente novamente.",
        ),
        CameraPreviewStatus::DeviceUnavailable => tr(
            locale,
            "settings.devices.previewUnavailable",
            "Nenhuma câmera disponível no momento.",
        ),
        CameraPreviewStatus::DeviceBusy => tr(
            locale,
            "settings.devices.previewBusy",
            "A câmera está sendo usada por outro aplicativo.",
        ),
        CameraPreviewStatus::Failed => tr(
            locale,
            "settings.devices.previewFailed",
            "Não foi possível iniciar a prévia da câmera.",
        ),
        CameraPreviewStatus::Inactive => tr(
            locale,
            "settings.devices.previewPlaceholder",
            "Prévia da câmera desativada",
        ),
        CameraPreviewStatus::Starting => tr(
            locale,
            "settings.devices.previewStarting",
            "Iniciando câmera…",
        ),
        CameraPreviewStatus::Active => SharedString::default(),
    }
}

pub struct CameraPreviewSurfaceProps {
    pub width: f32,
    pub height: f32,
    pub frame: Option<Arc<RenderImage>>,
    pub object_fit: ObjectFit,
    pub background_rgb: u32,
    pub border_rgb: Option<u32>,
    pub status: CameraPreviewStatus,
    pub status_text: SharedString,
    pub status_color_rgb: u32,
    pub icon_color_rgb: u32,
    pub spinner_color_rgb: u32,
    pub empty_action: Option<AnyElement>,
    pub active_overlay_action: Option<AnyElement>,
}

pub fn render_camera_preview_surface(props: CameraPreviewSurfaceProps) -> gpui::Div {
    let icon_name = match props.status {
        CameraPreviewStatus::Starting | CameraPreviewStatus::Active => "VideoRegular",
        CameraPreviewStatus::Inactive
        | CameraPreviewStatus::PermissionDenied
        | CameraPreviewStatus::DeviceUnavailable
        | CameraPreviewStatus::DeviceBusy
        | CameraPreviewStatus::Failed => "VideoOffRegular",
    };

    let has_frame = props.frame.is_some();

    div()
        .relative()
        .w(px(props.width))
        .h(px(props.height))
        .flex_none()
        .rounded(px(7.))
        .overflow_hidden()
        .bg(rgb(props.background_rgb))
        .when_some(props.border_rgb, |container, border| {
            container.border_1().border_color(rgb(border))
        })
        .when_some(props.frame, |container, frame| {
            container.child(img(frame).size_full().object_fit(props.object_fit))
        })
        .when(!has_frame, |container| {
            container.child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(tinted_fluent_icon(icon_name, props.icon_color_rgb, 24.))
                    .when(props.status == CameraPreviewStatus::Starting, |col| {
                        col.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(props.spinner_color_rgb))
                                .child("◌"),
                        )
                    })
                    .when(!props.status_text.is_empty(), |col| {
                        col.child(
                            div()
                                .text_center()
                                .text_size(px(13.))
                                .text_color(rgb(props.status_color_rgb))
                                .child(props.status_text),
                        )
                    })
                    .when_some(props.empty_action, |col, action| col.child(action)),
            )
        })
        .when_some(
            if has_frame {
                props.active_overlay_action
            } else {
                None
            },
            |container, action| {
                container.child(
                    div()
                        .absolute()
                        .bottom(px(10.))
                        .right(px(10.))
                        .child(action),
                )
            },
        )
}
