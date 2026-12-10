use std::{
    sync::{Arc, OnceLock},
    thread,
    time::Duration,
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

#[derive(Clone, Debug)]
pub(crate) struct MediaDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

pub(crate) fn discover_cameras() -> Result<Vec<MediaDeviceInfo>, String> {
    initialize_camera_backend()?;
    let backend = nokhwa::native_api_backend()
        .ok_or_else(|| "No native camera backend is available".to_owned())?;
    let devices = nokhwa::query(backend).map_err(|error| error.to_string())?;
    Ok(devices
        .into_iter()
        .map(|device| MediaDeviceInfo {
            id: device.index().as_string(),
            name: device.human_name(),
            is_default: false,
        })
        .collect())
}

pub(crate) fn discover_audio_devices()
-> Result<(Vec<MediaDeviceInfo>, Vec<MediaDeviceInfo>), String> {
    let host = cpal::default_host();
    let default_input_name = host
        .default_input_device()
        .and_then(|device| device.name().ok());
    let default_output_name = host
        .default_output_device()
        .and_then(|device| device.name().ok());
    let inputs = host
        .input_devices()
        .map_err(|error| error.to_string())?
        .filter_map(|device| {
            let name = device.name().ok()?;
            Some(MediaDeviceInfo {
                id: name.clone(),
                is_default: default_input_name.as_deref() == Some(name.as_str()),
                name,
            })
        })
        .collect();
    let outputs = host
        .output_devices()
        .map_err(|error| error.to_string())?
        .filter_map(|device| {
            let name = device.name().ok()?;
            Some(MediaDeviceInfo {
                id: name.clone(),
                is_default: default_output_name.as_deref() == Some(name.as_str()),
                name,
            })
        })
        .collect();
    Ok((inputs, outputs))
}

pub(crate) struct CameraPreviewCapture {
    camera: nokhwa::Camera,
}

impl CameraPreviewCapture {
    pub(crate) fn open(camera_id: Option<&str>) -> Result<Self, String> {
        use nokhwa::{
            Camera,
            pixel_format::RgbFormat,
            utils::{CameraIndex, RequestedFormat, RequestedFormatType},
        };

        initialize_camera_backend()?;
        let backend = nokhwa::native_api_backend()
            .ok_or_else(|| "No native camera backend is available".to_owned())?;
        let index = camera_id
            .filter(|value| !value.is_empty())
            .map(|value| {
                value
                    .parse::<u32>()
                    .map(CameraIndex::Index)
                    .unwrap_or_else(|_| CameraIndex::String(value.to_owned()))
            })
            .unwrap_or(CameraIndex::Index(0));
        let requested =
            RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
        let mut camera =
            Camera::with_backend(index, requested, backend).map_err(|error| error.to_string())?;
        camera.open_stream().map_err(|error| error.to_string())?;
        Ok(Self { camera })
    }

    pub(crate) fn next_rgba(&mut self) -> Result<image::RgbaImage, String> {
        use nokhwa::pixel_format::RgbFormat;

        let frame = self.camera.frame().map_err(|error| error.to_string())?;
        let decoded = frame
            .decode_image::<RgbFormat>()
            .map_err(|error| error.to_string())?;
        Ok(image::DynamicImage::ImageRgb8(decoded).to_rgba8())
    }
}

fn initialize_camera_backend() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        static INITIALIZATION: OnceLock<Result<(), String>> = OnceLock::new();
        return INITIALIZATION
            .get_or_init(|| {
                let (sender, receiver) = std::sync::mpsc::channel();
                nokhwa::nokhwa_initialize(move |allowed| {
                    let _ = sender.send(allowed);
                });
                match receiver.recv_timeout(Duration::from_secs(30)) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("Camera permission was denied".into()),
                    Err(error) => Err(format!("Camera initialization timed out: {error}")),
                }
            })
            .clone();
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(())
    }
}

pub(crate) fn check_audio_devices(
    input_id: Option<&str>,
    output_id: Option<&str>,
    cancelled: impl Fn() -> bool,
) -> Result<(), String> {
    let host = cpal::default_host();
    let input = select_audio_device(
        host.input_devices().map_err(|error| error.to_string())?,
        input_id,
    )
    .or_else(|| host.default_input_device())
    .ok_or_else(|| "No microphone is available".to_owned())?;
    let output = select_audio_device(
        host.output_devices().map_err(|error| error.to_string())?,
        output_id,
    )
    .or_else(|| host.default_output_device())
    .ok_or_else(|| "No audio output device is available".to_owned())?;

    let input_config = input
        .default_input_config()
        .map_err(|error| format!("Could not configure microphone: {error}"))?;
    let output_config = output
        .default_output_config()
        .map_err(|error| format!("Could not configure audio output: {error}"))?;
    let input_stream = build_input_test_stream(&input, &input_config)?;
    let (output_stream, playback_duration) = build_output_test_stream(&output, &output_config)?;
    input_stream
        .play()
        .map_err(|error| format!("Could not start microphone: {error}"))?;
    output_stream
        .play()
        .map_err(|error| format!("Could not start audio output: {error}"))?;

    let started = std::time::Instant::now();
    while started.elapsed() < playback_duration {
        if cancelled() {
            return Err("Audio test cancelled".into());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn select_audio_device(
    mut devices: impl Iterator<Item = cpal::Device>,
    selected_id: Option<&str>,
) -> Option<cpal::Device> {
    let selected_id = selected_id.filter(|id| !id.is_empty())?;
    devices.find(|device| device.name().ok().as_deref() == Some(selected_id))
}

fn build_input_test_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
) -> Result<cpal::Stream, String> {
    let sample_format = config.sample_format();
    let config: cpal::StreamConfig = config.clone().into();
    match sample_format {
        cpal::SampleFormat::F32 => build_input_stream::<f32>(device, &config),
        cpal::SampleFormat::F64 => build_input_stream::<f64>(device, &config),
        cpal::SampleFormat::I16 => build_input_stream::<i16>(device, &config),
        cpal::SampleFormat::U16 => build_input_stream::<u16>(device, &config),
        cpal::SampleFormat::I32 => build_input_stream::<i32>(device, &config),
        cpal::SampleFormat::U32 => build_input_stream::<u32>(device, &config),
        format => Err(format!("Unsupported microphone sample format: {format}")),
    }
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
{
    device
        .build_input_stream(
            config,
            move |_: &[T], _| {},
            |error| {
                eprintln!("[audio-test] input stream failed: {error}");
            },
            None,
        )
        .map_err(|error| format!("Could not open microphone stream: {error}"))
}

fn build_output_test_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
) -> Result<(cpal::Stream, Duration), String> {
    let sample_format = config.sample_format();
    let stream_config: cpal::StreamConfig = config.clone().into();
    let (mono_samples, source_rate) =
        decode_test_tone(include_bytes!("../../../assets/meeting-test-tone.wav"))?;
    let output_channels = usize::from(stream_config.channels);
    let output_rate = stream_config.sample_rate;
    let output_frames =
        ((mono_samples.len() as u64 * u64::from(output_rate)) / u64::from(source_rate)) as usize;
    let mut samples = Vec::with_capacity(output_frames * output_channels * 2);
    for _ in 0..2 {
        for frame in 0..output_frames {
            let source_position = frame as f64 * f64::from(source_rate) / f64::from(output_rate);
            let lower = (source_position.floor() as usize).min(mono_samples.len() - 1);
            let upper = (lower + 1).min(mono_samples.len() - 1);
            let fraction = (source_position - lower as f64) as f32;
            let sample = mono_samples[lower] * (1.0 - fraction) + mono_samples[upper] * fraction;
            samples.extend(std::iter::repeat_n(sample, output_channels));
        }
    }
    let duration = Duration::from_secs_f64((output_frames * 2) as f64 / f64::from(output_rate));
    let samples: Arc<[f32]> = samples.into();
    let stream = match sample_format {
        cpal::SampleFormat::F32 => build_output_stream::<f32>(device, &stream_config, samples),
        cpal::SampleFormat::F64 => build_output_stream::<f64>(device, &stream_config, samples),
        cpal::SampleFormat::I16 => build_output_stream::<i16>(device, &stream_config, samples),
        cpal::SampleFormat::U16 => build_output_stream::<u16>(device, &stream_config, samples),
        cpal::SampleFormat::I32 => build_output_stream::<i32>(device, &stream_config, samples),
        cpal::SampleFormat::U32 => build_output_stream::<u32>(device, &stream_config, samples),
        format => Err(format!("Unsupported audio output sample format: {format}")),
    }?;
    Ok((stream, duration))
}

fn decode_test_tone(bytes: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("The bundled audio test tone is not a valid WAV file".into());
    }

    let mut position = 12_usize;
    let mut format = None;
    let mut data = None;
    while position
        .checked_add(8)
        .is_some_and(|end| end <= bytes.len())
    {
        let chunk_id = &bytes[position..position + 4];
        let chunk_len =
            u32::from_le_bytes(bytes[position + 4..position + 8].try_into().unwrap()) as usize;
        let chunk_start = position + 8;
        let Some(chunk_end) = chunk_start.checked_add(chunk_len) else {
            return Err("The audio test tone contains an invalid chunk length".into());
        };
        let Some(chunk) = bytes.get(chunk_start..chunk_end) else {
            return Err("The audio test tone contains a truncated WAV chunk".into());
        };
        match chunk_id {
            b"fmt " if chunk.len() >= 16 => {
                format = Some((
                    u16::from_le_bytes([chunk[0], chunk[1]]),
                    u16::from_le_bytes([chunk[2], chunk[3]]),
                    u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                    u16::from_le_bytes([chunk[14], chunk[15]]),
                ));
            }
            b"data" => data = Some(chunk),
            _ => {}
        }
        position = chunk_end.saturating_add(chunk_len % 2);
    }

    let Some((encoding, channels, sample_rate, bits_per_sample)) = format else {
        return Err("The audio test tone has no WAV format chunk".into());
    };
    let Some(data) = data else {
        return Err("The audio test tone has no WAV data chunk".into());
    };
    if encoding != 1 || bits_per_sample != 16 || channels == 0 || sample_rate == 0 {
        return Err("The audio test tone uses an unsupported WAV format".into());
    }
    let channel_count = usize::from(channels);
    let samples = data
        .chunks_exact(2 * channel_count)
        .map(|frame| {
            frame
                .chunks_exact(2)
                .map(|sample| {
                    f32::from(i16::from_le_bytes([sample[0], sample[1]])) / f32::from(i16::MAX)
                })
                .sum::<f32>()
                / channels as f32
        })
        .collect::<Vec<_>>();
    if samples.is_empty() {
        return Err("The audio test tone contains no samples".into());
    }
    Ok((samples, sample_rate))
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<[f32]>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut position = 0_usize;
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                for sample in output {
                    *sample = T::from_sample(samples.get(position).copied().unwrap_or(0.0));
                    position = position.saturating_add(1);
                }
            },
            |error| {
                eprintln!("[audio-test] output stream failed: {error}");
            },
            None,
        )
        .map_err(|error| format!("Could not open audio output stream: {error}"))
}
