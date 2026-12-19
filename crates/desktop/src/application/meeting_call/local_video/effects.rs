//! Effects for local video.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
enum VideoBackgroundIdentity {
    None,
    Blur(BlurIntensity),
    SolidColor(u8, u8, u8),
    Image(PathBuf),
    ImageRgba {
        width: u32,
        height: u32,
        allocation: usize,
    },
    Remove,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::application::meeting_call) struct LocalVideoEffectsIdentity {
    background: VideoBackgroundIdentity,
    brightness: u32,
    contrast: u32,
    saturation: u32,
    gamma: u32,
    soft_focus: u32,
    auto_framing: bool,
    mirror: bool,
    mask_age_ms: u64,
    mask_smoothing: u32,
    mask_fail_closed: bool,
}

pub(in crate::application::meeting_call) fn local_video_effects_config(
    kind: LocalVideoKind,
    effects: Option<&Arc<native_media_effects::NativeMediaEffects>>,
) -> Option<VideoEffectsConfig> {
    (kind == LocalVideoKind::Camera)
        .then(|| effects.map(|effects| effects.video().config()))
        .flatten()
}

pub(in crate::application::meeting_call) fn local_video_effects_identity(
    config: &VideoEffectsConfig,
) -> LocalVideoEffectsIdentity {
    let background = match &config.background {
        BackgroundMode::None => VideoBackgroundIdentity::None,
        BackgroundMode::Blur(intensity) => VideoBackgroundIdentity::Blur(*intensity),
        BackgroundMode::SolidColor { r, g, b } => VideoBackgroundIdentity::SolidColor(*r, *g, *b),
        BackgroundMode::Image { path } => VideoBackgroundIdentity::Image(path.clone()),
        BackgroundMode::ImageRgba {
            width,
            height,
            rgba,
        } => VideoBackgroundIdentity::ImageRgba {
            width: *width,
            height: *height,
            allocation: rgba.as_ptr() as usize,
        },
        BackgroundMode::Remove => VideoBackgroundIdentity::Remove,
    };
    LocalVideoEffectsIdentity {
        background,
        brightness: config.color.brightness.to_bits(),
        contrast: config.color.contrast.to_bits(),
        saturation: config.color.saturation.to_bits(),
        gamma: config.color.gamma.to_bits(),
        soft_focus: config.soft_focus.to_bits(),
        auto_framing: config.auto_framing,
        mirror: config.mirror,
        mask_age_ms: config.mask_policy.max_mask_age_ms,
        mask_smoothing: config.mask_policy.temporal_smoothing.to_bits(),
        mask_fail_closed: config.mask_policy.fail_closed,
    }
}

pub(in crate::application::meeting_call) fn local_video_effects_enabled(
    config: Option<&VideoEffectsConfig>,
) -> bool {
    config.is_some_and(|config| !config.is_bypass())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::application::meeting_call) enum LocalVideoEffectsRoute {
    Bypass,
    Native,
    External,
}

pub(in crate::application::meeting_call) fn trace_video_effect_configuration_failure(
    kind: LocalVideoKind,
    generation: u64,
    detail: &str,
) {
    crate::startup_trace::meeting_event(
        "meeting_media_stage",
        generation,
        "meeting-call",
        &format!(
            "kind={} stage=effects_configure outcome=error error_class={} detail_hash={}",
            if kind == LocalVideoKind::Camera {
                "camera"
            } else {
                "screen"
            },
            meeting_media_error_class(detail),
            crate::startup_trace::short_hash(detail)
        ),
    );
}

pub(in crate::application::meeting_call) fn configure_local_video_effects(
    encoder: &mut dyn RealtimeVideoEncoder,
    config: Option<&VideoEffectsConfig>,
    effects: Option<&Arc<native_media_effects::NativeMediaEffects>>,
    current_route: LocalVideoEffectsRoute,
) -> Result<LocalVideoEffectsRoute, String> {
    let mut current_route = current_route;
    let active_config = config.filter(|config| !config.is_bypass());
    #[cfg(target_os = "macos")]
    {
        if let Some(config) = active_config
            && let Some((settings, background)) = macos_native_effect_settings(config)
        {
            if current_route == LocalVideoEffectsRoute::External {
                let _ = encoder.set_video_processor(None);
                current_route = LocalVideoEffectsRoute::Bypass;
            }
            if encoder.set_processing(settings).is_ok()
                && encoder.set_background_image(background).is_ok()
            {
                return Ok(LocalVideoEffectsRoute::Native);
            }
        }

        if current_route == LocalVideoEffectsRoute::Native {
            let _ = encoder.set_background_image(None);
            let _ = encoder.set_processing(VideoProcessingSettings::default());
            current_route = LocalVideoEffectsRoute::Bypass;
        }
    }

    if active_config.is_some() {
        let Some(effects) = effects else {
            return Err(String::from("video effects engine is unavailable"));
        };
        if current_route != LocalVideoEffectsRoute::External {
            let processor = effects
                .create_video_pipeline()
                .map_err(|error| error.to_string())?;
            encoder
                .set_video_processor(Some(Box::new(processor)))
                .map_err(|error| error.to_string())?;
        }
        Ok(LocalVideoEffectsRoute::External)
    } else {
        if current_route == LocalVideoEffectsRoute::External {
            let _ = encoder.set_video_processor(None);
        }
        Ok(LocalVideoEffectsRoute::Bypass)
    }
}

#[cfg(target_os = "macos")]
pub(in crate::application::meeting_call) fn macos_native_effect_settings(
    config: &VideoEffectsConfig,
) -> Option<(VideoProcessingSettings, Option<Arc<VideoBackgroundImage>>)> {
    if !config.color.is_neutral()
        || config.mirror
        || config.mask_policy != native_media_effects::MaskPolicy::default()
    {
        return None;
    }

    let mut background_blur = false;
    let mut background_image = None;
    match &config.background {
        BackgroundMode::None | BackgroundMode::Blur(BlurIntensity::Off) => {}
        BackgroundMode::Blur(_) => background_blur = true,
        BackgroundMode::SolidColor { r, g, b } => {
            background_blur = true;
            let rgba: Arc<[u8]> = Arc::from([*r, *g, *b, 255]);
            background_image = VideoBackgroundImage::new(1, 1, rgba).ok().map(Arc::new);
        }
        BackgroundMode::ImageRgba {
            width,
            height,
            rgba,
        } => {
            background_blur = true;
            background_image = VideoBackgroundImage::new(*width, *height, rgba.clone())
                .ok()
                .map(Arc::new);
        }
        BackgroundMode::Image { .. } | BackgroundMode::Remove => return None,
    }

    if matches!(
        &config.background,
        BackgroundMode::SolidColor { .. } | BackgroundMode::ImageRgba { .. }
    ) && background_image.is_none()
    {
        return None;
    }

    Some((
        VideoProcessingSettings {
            brightness: (1.0 + config.color.brightness).max(0.0),
            soft_focus_strength: config.soft_focus,
            auto_framing: config.auto_framing,
            background_blur,
        },
        background_image,
    ))
}
