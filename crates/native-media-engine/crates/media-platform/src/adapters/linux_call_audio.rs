//! Linux call-audio adapter built on the native PipeWire capture/playback
//! streams. Bluetooth profile changes are owned by the microphone capture
//! session so an error during setup or normal teardown restores the old route.

use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use ruopus::{Application, OpusDecoder, OpusEncoder};
use serde_json::Value;
use superiorteams_media_application::ports::{
    audio::AudioCheckError,
    call_audio::{
        CallAudioError, CallAudioPort, MAX_OPUS_CALL_BYTES, OPUS_CALL_FRAME_SAMPLES, OPUS_CLOCK_HZ,
        VoiceCallRouteLease, VoiceCapture, VoicePacket, VoicePlayback,
    },
    foundation::{AudioEndpoints, DeviceInventoryPort},
};
use superiorteams_media_core::{
    audio::{AudioBlock, AudioDirection, AudioEndpoint, AudioFormat, AudioFormatConverter},
    processing::{AudioProcessor, AudioRenderReferenceSink},
};

use super::NativePlatformAdapters;
use crate::linux::parse_linux_pipewire_bluetooth_cards;
use crate::{
    LinuxPipeWireAudioCapture, LinuxPipeWireAudioPlayback, PipeWireAudioPlaybackSubmitError,
    discover_linux_pipewire_audio_endpoints,
};

const OPUS_FRAME_SAMPLES: usize = OPUS_CALL_FRAME_SAMPLES as usize;
const MAX_CAPTURE_CONVERSION: usize = 65_536;
const MAX_DECODE_FRAMES: usize = 5_760;
const PIPEWIRE_PLAYBACK_FORMAT_RATE: u32 = OPUS_CLOCK_HZ;
const PIPEWIRE_PLAYBACK_FORMAT_CHANNELS: u16 = 2;
const WIRED_PREFILL_MS: u32 = 80;
const BLUETOOTH_PREFILL_MS: u32 = 100;
const WIRED_LOW_WATER_MS: u32 = 40;
const WIRED_HIGH_WATER_MS: u32 = 140;
const BLUETOOTH_LOW_WATER_MS: u32 = 60;
const BLUETOOTH_HIGH_WATER_MS: u32 = 200;
const MAX_PLAYBACK_STAGING_MS: u32 = 250;

impl DeviceInventoryPort<AudioEndpoints> for NativePlatformAdapters {
    type Output = Vec<AudioEndpoint>;
    type Error = AudioCheckError;

    fn discover_devices(&self, _: AudioEndpoints) -> Result<Self::Output, Self::Error> {
        discover_linux_pipewire_audio_endpoints().map_err(AudioCheckError::Backend)
    }
}

impl CallAudioPort for NativePlatformAdapters {
    fn prepare_voice_call_route(
        &self,
        input_id: Option<&str>,
        output_id: Option<&str>,
    ) -> Result<Option<Box<dyn VoiceCallRouteLease>>, CallAudioError> {
        let input = resolve_endpoint(input_id, AudioDirection::Input)?;
        let output = resolve_endpoint(output_id, AudioDirection::Output)?;
        let (input_id, output_id, profile_restore) = prepare_bluetooth_call_route(&input, &output)?;
        Ok(Some(Box::new(LinuxVoiceCallRouteLease {
            input_id,
            output_id,
            _profile_restore: profile_restore,
        })))
    }

    fn request_voice_capture_access(&self) -> Result<mpsc::Receiver<bool>, CallAudioError> {
        // PipeWire/WirePlumber evaluates access when the selected stream is
        // created; Linux has no app-level microphone permission portal.
        let (sender, receiver) = mpsc::channel();
        let _ = sender.send(true);
        Ok(receiver)
    }

    fn open_voice_capture(
        &self,
        device_id: Option<&str>,
    ) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
        let selected = resolve_endpoint(device_id, AudioDirection::Input)?;
        let (target, profile_restore) = prepare_bluetooth_microphone(&selected.id)?;
        let device = LinuxPipeWireAudioCapture::start(&target).map_err(backend)?;
        let metrics = device.metrics();
        let source_format =
            AudioFormat::new(metrics.sample_rate_hz, metrics.channels).map_err(backend)?;
        let converter = AudioFormatConverter::new(source_format, opus_format(1));
        let max_frames = converter
            .output_frames(MAX_CAPTURE_CONVERSION / usize::from(source_format.channels()))
            .map_err(backend)?;
        let max_samples = max_frames.min(MAX_CAPTURE_CONVERSION);
        let mut encoder = OpusEncoder::new(1);
        encoder.set_application(Application::Voip);
        encoder.set_bitrate(Some(32_000));
        Ok(Box::new(PipeWireVoiceCapture {
            device,
            // Drop the stream before restoring the profile. The guard is also
            // dropped if a later field initialization fails.
            profile_restore,
            converter,
            source_format,
            encoder,
            pcm: vec![0.0; max_samples.max(OPUS_FRAME_SAMPLES)],
            position: 0,
            end: 0,
            previous_sequence: None,
            next_timestamp: 0,
            timestamp_ns: 0,
            rate_remainder: 0,
            packet_sequence: 0,
            processor: None,
        }))
    }

    fn open_system_voice_capture(&self) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
        let selected = resolve_endpoint(None, AudioDirection::Output)?;
        let device =
            LinuxPipeWireAudioCapture::start_sink_monitor(&selected.id).map_err(backend)?;
        let metrics = device.metrics();
        let source_format =
            AudioFormat::new(metrics.sample_rate_hz, metrics.channels).map_err(backend)?;
        let converter = AudioFormatConverter::new(source_format, opus_format(1));
        let max_frames = converter
            .output_frames(MAX_CAPTURE_CONVERSION / usize::from(source_format.channels()))
            .map_err(backend)?;
        let mut encoder = OpusEncoder::new(1);
        encoder.set_application(Application::Voip);
        encoder.set_bitrate(Some(64_000));
        Ok(Box::new(PipeWireVoiceCapture {
            device,
            profile_restore: None,
            converter,
            source_format,
            encoder,
            pcm: vec![
                0.0;
                max_frames
                    .min(MAX_CAPTURE_CONVERSION)
                    .max(OPUS_FRAME_SAMPLES)
            ],
            position: 0,
            end: 0,
            previous_sequence: None,
            next_timestamp: 0,
            timestamp_ns: 0,
            rate_remainder: 0,
            packet_sequence: 0,
            processor: None,
        }))
    }

    fn open_voice_playback(
        &self,
        device_id: Option<&str>,
    ) -> Result<Box<dyn VoicePlayback>, CallAudioError> {
        let selected = resolve_endpoint(device_id, AudioDirection::Output)?;
        let bluetooth = is_bluetooth_node_name(&selected.id);
        let format = AudioFormat::new(
            PIPEWIRE_PLAYBACK_FORMAT_RATE,
            PIPEWIRE_PLAYBACK_FORMAT_CHANNELS,
        )
        .expect("fixed voice playback format is valid");
        let device =
            LinuxPipeWireAudioPlayback::start_for_voice_call(Some(&selected.id), format, bluetooth)
                .map_err(backend)?;
        let prefill_ms = if bluetooth {
            BLUETOOTH_PREFILL_MS
        } else {
            WIRED_PREFILL_MS
        };
        let low_water_ms = if bluetooth {
            BLUETOOTH_LOW_WATER_MS
        } else {
            WIRED_LOW_WATER_MS
        };
        let high_water_ms = if bluetooth {
            BLUETOOTH_HIGH_WATER_MS
        } else {
            WIRED_HIGH_WATER_MS
        };
        let channels = usize::from(format.channels());
        let frames_for_ms = |ms: u32| {
            usize::try_from(u64::from(format.sample_rate_hz()) * u64::from(ms) / 1_000)
                .unwrap_or(usize::MAX)
        };
        let staging_capacity = frames_for_ms(MAX_PLAYBACK_STAGING_MS)
            .saturating_mul(channels)
            .min(PLAYBACK_STAGING_MAX_SAMPLES);
        Ok(Box::new(PipeWireVoicePlayback {
            device,
            decoder: OpusDecoder::new(2),
            converter: AudioFormatConverter::new(opus_format(2), format),
            scratch: vec![0.0; MAX_DECODE_FRAMES.saturating_mul(channels)],
            pending: Vec::with_capacity(staging_capacity),
            staging_capacity,
            prefill_frames: frames_for_ms(prefill_ms),
            low_water_frames: frames_for_ms(low_water_ms),
            high_water_frames: frames_for_ms(high_water_ms),
            prefill_complete: false,
            holding_for_high_water: false,
            render_reference_sink: None,
            render_sequence: 0,
            render_timestamp_ns: 0,
        }))
    }
}

const PLAYBACK_STAGING_MAX_SAMPLES: usize =
    (PIPEWIRE_PLAYBACK_FORMAT_RATE as usize * MAX_PLAYBACK_STAGING_MS as usize / 1_000)
        * PIPEWIRE_PLAYBACK_FORMAT_CHANNELS as usize;

struct LinuxVoiceCallRouteLease {
    input_id: String,
    output_id: String,
    _profile_restore: Option<BluetoothProfileRestore>,
}

impl VoiceCallRouteLease for LinuxVoiceCallRouteLease {
    fn input_id(&self) -> Option<&str> {
        Some(&self.input_id)
    }

    fn output_id(&self) -> Option<&str> {
        Some(&self.output_id)
    }
}

struct PipeWireVoiceCapture {
    device: LinuxPipeWireAudioCapture,
    profile_restore: Option<BluetoothProfileRestore>,
    converter: AudioFormatConverter,
    source_format: AudioFormat,
    encoder: OpusEncoder,
    pcm: Vec<f32>,
    position: usize,
    end: usize,
    previous_sequence: Option<u64>,
    next_timestamp: u32,
    timestamp_ns: u64,
    rate_remainder: u64,
    packet_sequence: u64,
    processor: Option<Box<dyn AudioProcessor>>,
}

impl Drop for PipeWireVoiceCapture {
    fn drop(&mut self) {
        let _ = self.device.stop();
        // Restoring HFP before the PipeWire stream is stopped can invalidate
        // the active source. Explicitly release the guard after stream stop.
        self.profile_restore.take();
    }
}

impl VoiceCapture for PipeWireVoiceCapture {
    fn next_opus(&mut self) -> Result<Option<VoicePacket>, CallAudioError> {
        if self.end.saturating_sub(self.position) < OPUS_FRAME_SAMPLES {
            self.fill()?;
        }
        if self.end.saturating_sub(self.position) < OPUS_FRAME_SAMPLES {
            return Ok(None);
        }

        let frame_end = self.position + OPUS_FRAME_SAMPLES;
        let microphone_samples = &self.pcm[self.position..frame_end];
        let microphone_rms = frame_rms(microphone_samples);
        let voice_detected = self.processor.as_mut().and_then(|processor| {
            processor.analyze_voice_activity(microphone_samples, OPUS_CLOCK_HZ, 1)
        });
        if let Some(processor) = self.processor.as_mut() {
            let mut block = AudioBlock::new(
                self.packet_sequence,
                self.timestamp_ns,
                opus_format(1),
                microphone_samples.to_vec(),
            )
            .map_err(backend)?;
            processor.process(&mut block).map_err(backend)?;
            if let Some(samples) = block.samples_mut() {
                self.pcm[self.position..frame_end].copy_from_slice(samples);
            }
        }

        let pcm = &self.pcm[self.position..frame_end];
        let rms = frame_rms(pcm);
        let payload = self
            .encoder
            .encode_auto(pcm, MAX_OPUS_CALL_BYTES)
            .map_err(backend)?;
        self.position = frame_end;
        let timestamp = self.next_timestamp;
        self.next_timestamp = self.next_timestamp.wrapping_add(OPUS_CALL_FRAME_SAMPLES);
        self.timestamp_ns = self.timestamp_ns.saturating_add(20_000_000);
        self.packet_sequence = self.packet_sequence.wrapping_add(1);
        Ok(Some(VoicePacket {
            payload,
            timestamp,
            rms,
            microphone_rms: Some(microphone_rms),
            voice_detected,
        }))
    }

    fn set_audio_processor(
        &mut self,
        processor: Option<Box<dyn AudioProcessor>>,
    ) -> Result<(), CallAudioError> {
        self.processor = processor;
        Ok(())
    }
}

impl PipeWireVoiceCapture {
    fn compact(&mut self) {
        if self.position == 0 {
            return;
        }
        let remaining = self.end.saturating_sub(self.position);
        if remaining > 0 {
            self.pcm.copy_within(self.position..self.end, 0);
        }
        self.position = 0;
        self.end = remaining;
    }

    fn fill(&mut self) -> Result<(), CallAudioError> {
        self.compact();
        for _ in 0..16 {
            let Some(block) = self.device.next_block(Duration::ZERO).map_err(backend)? else {
                break;
            };
            let metadata = block.metadata();
            if self
                .previous_sequence
                .is_none_or(|previous| metadata.sequence != previous.wrapping_add(1))
            {
                self.position = 0;
                self.end = 0;
                self.rate_remainder = 0;
                self.next_timestamp = (u128::from(metadata.timestamp_ns)
                    * u128::from(OPUS_CLOCK_HZ)
                    / 1_000_000_000) as u32;
                self.timestamp_ns = metadata.timestamp_ns;
                self.encoder.reset();
                if let Some(processor) = self.processor.as_mut() {
                    processor.reset();
                }
            }
            self.previous_sequence = Some(metadata.sequence);
            let input_frames = block.samples().len() / usize::from(self.source_format.channels());
            let scaled = input_frames as u64 * u64::from(OPUS_CLOCK_HZ) + self.rate_remainder;
            let frames_to_keep =
                usize::try_from(scaled / u64::from(self.source_format.sample_rate_hz()))
                    .unwrap_or(usize::MAX);
            if frames_to_keep > self.pcm.len().saturating_sub(self.end) {
                self.compact();
            }
            if frames_to_keep > self.pcm.len().saturating_sub(self.end) {
                if self.end.saturating_sub(self.position) >= OPUS_FRAME_SAMPLES {
                    break;
                }
                return Err(backend("microphone conversion buffer capacity exceeded"));
            }
            self.rate_remainder = scaled % u64::from(self.source_format.sample_rate_hz());
            if self.converter.source_format() == self.converter.target_format() {
                let samples = frames_to_keep.min(input_frames);
                self.pcm[self.end..self.end + samples].copy_from_slice(&block.samples()[..samples]);
            } else {
                self.converter
                    .convert_interleaved(block.samples(), &mut self.pcm[self.end..])
                    .map_err(backend)?;
            }
            self.end += frames_to_keep;
            if self.end.saturating_sub(self.position) >= OPUS_FRAME_SAMPLES {
                break;
            }
        }
        Ok(())
    }
}

struct PipeWireVoicePlayback {
    device: LinuxPipeWireAudioPlayback,
    decoder: OpusDecoder,
    converter: AudioFormatConverter,
    scratch: Vec<f32>,
    pending: Vec<f32>,
    staging_capacity: usize,
    prefill_frames: usize,
    low_water_frames: usize,
    high_water_frames: usize,
    prefill_complete: bool,
    holding_for_high_water: bool,
    render_reference_sink: Option<Arc<dyn AudioRenderReferenceSink>>,
    render_sequence: u64,
    render_timestamp_ns: u64,
}

impl VoicePlayback for PipeWireVoicePlayback {
    fn play_opus(&mut self, input: &[u8]) -> Result<(), CallAudioError> {
        if input.is_empty() || input.len() > 1_500 {
            return Err(backend("invalid Opus packet size"));
        }
        let decoded = self.decoder.decode_packet(input).map_err(backend)?;
        if decoded.len() > MAX_DECODE_FRAMES * 2 || !decoded.len().is_multiple_of(2) {
            return Err(backend(
                "decoded Opus packet exceeds the stereo frame budget",
            ));
        }
        let converted_frames = self
            .converter
            .convert_interleaved(&decoded, &mut self.scratch)
            .map_err(backend)?;
        let converted_samples = converted_frames
            .checked_mul(usize::from(self.converter.target_format().channels()))
            .ok_or_else(|| backend("decoded voice frame count overflowed"))?;
        if converted_samples > self.scratch.len() {
            return Err(backend(
                "voice conversion exceeded its bounded scratch buffer",
            ));
        }

        if self.holding_for_high_water {
            let queued = self.queued_frames();
            if queued <= self.low_water_frames {
                self.holding_for_high_water = false;
            } else {
                return Ok(());
            }
        } else if self.queued_frames() >= self.high_water_frames {
            self.holding_for_high_water = true;
            return Ok(());
        }

        if !self.prefill_complete {
            if self.pending.len().saturating_add(converted_samples) > self.staging_capacity {
                // Keep the newest bounded audio if startup is delayed rather
                // than growing a stale backlog.
                self.pending.clear();
            }
            self.pending
                .extend_from_slice(&self.scratch[..converted_samples]);
            let channels = usize::from(self.converter.target_format().channels());
            if self.pending.len() / channels < self.prefill_frames {
                return Ok(());
            }
            let channels = usize::from(self.converter.target_format().channels());
            let submitted_frames = submit_voice_samples(
                &self.device,
                &self.render_reference_sink,
                &mut self.render_sequence,
                &mut self.render_timestamp_ns,
                self.converter.target_format(),
                &self.pending,
            )?;
            let submitted_samples = submitted_frames.saturating_mul(channels);
            if submitted_samples > 0 {
                self.pending
                    .drain(..submitted_samples.min(self.pending.len()));
            }
            if self.pending.is_empty() {
                self.prefill_complete = true;
            }
            return Ok(());
        }

        submit_voice_samples(
            &self.device,
            &self.render_reference_sink,
            &mut self.render_sequence,
            &mut self.render_timestamp_ns,
            self.converter.target_format(),
            &self.scratch[..converted_samples],
        )?;
        Ok(())
    }

    fn set_render_reference_sink(
        &mut self,
        sink: Option<Arc<dyn AudioRenderReferenceSink>>,
    ) -> Result<(), CallAudioError> {
        self.render_reference_sink = sink;
        Ok(())
    }
}

impl PipeWireVoicePlayback {
    fn queued_frames(&self) -> usize {
        let metrics = self.device.metrics();
        usize::try_from(
            metrics
                .frames_submitted
                .saturating_sub(metrics.frames_played)
                .saturating_sub(metrics.discarded_frames),
        )
        .unwrap_or(usize::MAX)
    }
}

fn submit_voice_samples(
    device: &LinuxPipeWireAudioPlayback,
    render_reference_sink: &Option<Arc<dyn AudioRenderReferenceSink>>,
    render_sequence: &mut u64,
    render_timestamp_ns: &mut u64,
    format: AudioFormat,
    samples: &[f32],
) -> Result<usize, CallAudioError> {
    let channels = usize::from(format.channels());
    if channels == 0 || !samples.len().is_multiple_of(channels) {
        return Err(backend("voice playback samples do not contain full frames"));
    }
    let mut frame_offset = 0;
    let total_frames = samples.len() / channels;
    while frame_offset < total_frames {
        let mut buffer = match device.try_acquire_buffer() {
            Ok(buffer) => buffer,
            Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty)
            | Err(PipeWireAudioPlaybackSubmitError::QueueFull) => return Ok(frame_offset),
            Err(error) => return Err(backend(error)),
        };
        let frames = (total_frames - frame_offset).min(buffer.maximum_frames_per_channel());
        if frames == 0 {
            return Err(backend(
                "PipeWire playback negotiated an empty output buffer",
            ));
        }
        let sample_start = frame_offset * channels;
        let sample_end = sample_start + frames * channels;
        buffer.samples_mut()[..frames * channels]
            .copy_from_slice(&samples[sample_start..sample_end]);
        match buffer.submit(frames) {
            Ok(()) => {
                if let Some(sink) = render_reference_sink.as_ref()
                    && let Ok(block) = AudioBlock::new(
                        *render_sequence,
                        *render_timestamp_ns,
                        format,
                        samples[sample_start..sample_end].to_vec(),
                    )
                {
                    sink.on_render_audio(&block);
                }
                {
                    *render_sequence = (*render_sequence).wrapping_add(1);
                    *render_timestamp_ns = (*render_timestamp_ns).saturating_add(
                        (frames as u128 * 1_000_000_000 / u128::from(format.sample_rate_hz()))
                            .min(u128::from(u64::MAX)) as u64,
                    );
                }
            }
            Err(PipeWireAudioPlaybackSubmitError::QueueFull)
            | Err(PipeWireAudioPlaybackSubmitError::BufferPoolEmpty) => return Ok(frame_offset),
            Err(error) => return Err(backend(error)),
        }
        frame_offset += frames;
    }
    Ok(frame_offset)
}

fn resolve_endpoint(
    requested_id: Option<&str>,
    direction: AudioDirection,
) -> Result<AudioEndpoint, CallAudioError> {
    let endpoints = discover_linux_pipewire_audio_endpoints().map_err(backend)?;
    if let Some(id) = requested_id {
        if let Some(endpoint) = endpoints
            .into_iter()
            .find(|endpoint| endpoint.direction == direction && endpoint.id == id)
        {
            return Ok(endpoint);
        }
        if direction == AudioDirection::Input
            && id.starts_with("bluez_input.")
            && let Some(card) = crate::linux::discover_linux_pipewire_bluetooth_cards()
                .map_err(backend)?
                .into_iter()
                .find(|card| {
                    card.voice_profile_available() && headset_matches(id, &card.device_name)
                })
        {
            return Ok(AudioEndpoint {
                id: id.to_owned(),
                name: card.description,
                direction,
                is_default: false,
            });
        }
        return Err(backend(format!(
            "selected PipeWire audio endpoint '{id}' is unavailable"
        )));
    }
    endpoints
        .into_iter()
        .find(|endpoint| endpoint.direction == direction && endpoint.is_default)
        .ok_or_else(|| {
            backend(format!(
                "no default PipeWire {direction:?} endpoint is available"
            ))
        })
}

fn node_belongs_to_device(dump: &Value, node_name: &str, device_id: u32) -> bool {
    dump.as_array().is_some_and(|objects| {
        objects.iter().any(|object| {
            if object.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Node") {
                return false;
            }
            let Some(props) = object.pointer("/info/props") else {
                return false;
            };
            let Some(name) = props.get("node.name").and_then(Value::as_str) else {
                return false;
            };
            let node_device_id = props
                .get("device.id")
                .and_then(Value::as_u64)
                .or_else(|| props.get("device.id")?.as_str()?.parse().ok());
            name == node_name && node_device_id == Some(u64::from(device_id))
        })
    })
}

fn is_bluetooth_node_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("bluez_")
}

struct BluetoothProfileRestore {
    card_id: u32,
    profile_index: u32,
}

impl Drop for BluetoothProfileRestore {
    fn drop(&mut self) {
        let _ = set_card_profile(self.card_id, self.profile_index);
    }
}

fn prepare_bluetooth_microphone(
    selected_input: &str,
) -> Result<(String, Option<BluetoothProfileRestore>), CallAudioError> {
    let Some(route) = prepare_bluetooth_headset(selected_input, None)? else {
        return Ok((selected_input.to_owned(), None));
    };
    Ok((route.source_name, route.profile_restore))
}

fn prepare_bluetooth_call_route(
    input: &AudioEndpoint,
    output: &AudioEndpoint,
) -> Result<(String, String, Option<BluetoothProfileRestore>), CallAudioError> {
    let Some(route) = prepare_bluetooth_headset(&input.id, Some(&output.id))? else {
        return Ok((input.id.clone(), output.id.clone(), None));
    };
    let output_id = if route.output_belongs_to_headset {
        route.sink_name
    } else {
        output.id.clone()
    };
    // Keep the source ID stable for selection persistence and inventory
    // lookups; `open_voice_capture` resolves it to the active HFP node name.
    Ok((input.id.clone(), output_id, route.profile_restore))
}

struct PreparedBluetoothHeadset {
    source_name: String,
    sink_name: String,
    output_belongs_to_headset: bool,
    profile_restore: Option<BluetoothProfileRestore>,
}

fn prepare_bluetooth_headset(
    selected_input: &str,
    selected_output: Option<&str>,
) -> Result<Option<PreparedBluetoothHeadset>, CallAudioError> {
    if !selected_input
        .to_ascii_lowercase()
        .starts_with("bluez_input.")
    {
        return Ok(None);
    }
    let dump = pipewire_dump().map_err(backend)?;
    let Some(card) = parse_linux_pipewire_bluetooth_cards(&dump)
        .into_iter()
        .find(|card| headset_matches(selected_input, &card.device_name))
    else {
        return Err(backend(format!(
            "selected Bluetooth microphone '{selected_input}' has no connected PipeWire headset device"
        )));
    };
    let output_belongs_to_headset =
        selected_output.is_some_and(|name| node_belongs_to_device(&dump, name, card.id));
    let (profile_name, profile_restore) = if is_voice_profile(&card.active_profile) {
        (card.active_profile.clone(), None)
    } else {
        let Some(profile) = preferred_voice_profile(&card.profiles) else {
            return Err(backend(format!(
                "Bluetooth headset '{}' does not advertise an HFP/HSP voice profile",
                card.device_name
            )));
        };
        let Some(previous_profile_index) = card.active_profile_index else {
            return Err(backend(format!(
                "PipeWire did not report the active profile for Bluetooth headset '{}'",
                card.device_name
            )));
        };
        let restore = BluetoothProfileRestore {
            card_id: card.id,
            profile_index: previous_profile_index,
        };
        // The restore guard exists before the command because WirePlumber may
        // apply the change even when the command response is lost or delayed.
        set_card_profile(card.id, profile.index).map_err(backend)?;
        (profile.name.clone(), Some(restore))
    };
    let Some((source_name, sink_name)) = wait_for_voice_nodes(card.id, &profile_name) else {
        return Err(backend(format!(
            "PipeWire did not expose both Bluetooth voice nodes after selecting '{}'",
            card.device_name
        )));
    };
    Ok(Some(PreparedBluetoothHeadset {
        source_name,
        sink_name,
        output_belongs_to_headset,
        profile_restore,
    }))
}

fn headset_matches(input_name: &str, device_name: &str) -> bool {
    let Some(device_suffix) = device_name.strip_prefix("bluez_card.") else {
        return false;
    };
    if device_suffix.is_empty() {
        return false;
    }
    let Some(input_suffix) = input_name.strip_prefix("bluez_input.") else {
        return false;
    };
    input_suffix == device_suffix
        || input_suffix
            .strip_prefix(device_suffix)
            .is_some_and(|tail| tail.starts_with('.'))
}

fn preferred_voice_profile(
    profiles: &[crate::linux::LinuxPipeWireBluetoothProfile],
) -> Option<&crate::linux::LinuxPipeWireBluetoothProfile> {
    // Prefer wideband HFP (headset-head-unit / mSBC) over narrowband CVSD (8 kHz).
    const PREFERRED_ORDER: [&str; 3] = [
        "headset-head-unit",
        "headset-head-unit-msbc",
        "headset-head-unit-cvsd",
    ];
    PREFERRED_ORDER.iter().find_map(|name| {
        profiles
            .iter()
            .find(|profile| profile.available && profile.name == *name)
    })
}

fn is_voice_profile(profile: &str) -> bool {
    matches!(
        profile,
        "headset-head-unit" | "headset-head-unit-cvsd" | "headset-head-unit-msbc"
    )
}

fn wait_for_voice_nodes(card_id: u32, profile_name: &str) -> Option<(String, String)> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(dump) = pipewire_dump()
            && let Some(nodes) = voice_nodes_for_active_profile(&dump, card_id, profile_name)
        {
            return Some(nodes);
        }
        thread::sleep(Duration::from_millis(150));
    }
    None
}

fn voice_nodes_for_active_profile(
    dump: &Value,
    card_id: u32,
    profile_name: &str,
) -> Option<(String, String)> {
    let objects = dump.as_array()?;
    let card_active = objects.iter().any(|object| {
        object.get("id").and_then(Value::as_u64) == Some(u64::from(card_id))
            && object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Device")
            && object
                .pointer("/info/params/Profile/0/name")
                .and_then(Value::as_str)
                == Some(profile_name)
    });
    if !card_active {
        return None;
    }
    let mut source_name = None;
    let mut sink_name = None;
    for object in objects {
        if object.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let Some(props) = object.pointer("/info/props") else {
            continue;
        };
        let Some(device_id) = props
            .get("device.id")
            .and_then(Value::as_u64)
            .or_else(|| props.get("device.id")?.as_str()?.parse().ok())
        else {
            continue;
        };
        if device_id != u64::from(card_id) {
            continue;
        }
        let (Some(name), Some(media_class)) = (
            props.get("node.name").and_then(Value::as_str),
            props.get("media.class").and_then(Value::as_str),
        ) else {
            continue;
        };
        match media_class {
            "Audio/Source" => source_name = Some(name.to_owned()),
            "Audio/Sink" => sink_name = Some(name.to_owned()),
            _ => continue,
        }
    }
    Some((source_name?, sink_name?))
}

fn pipewire_dump() -> Result<Value, String> {
    let output = crate::linux::run_bounded_command("pw-dump", &[])?;
    if !output.status.success() {
        return Err(format!(
            "pw-dump failed while resolving Bluetooth audio route: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("PipeWire returned malformed device information: {error}"))
}

fn set_card_profile(card_id: u32, profile_index: u32) -> Result<(), String> {
    let card = card_id.to_string();
    let profile = profile_index.to_string();
    let output = crate::linux::run_bounded_command("wpctl", &["set-profile", &card, &profile])?;
    if !output.status.success() {
        return Err(format!(
            "wpctl could not set Bluetooth card {card_id} to profile {profile_index}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(dump) = pipewire_dump()
            && dump.as_array().is_some_and(|objects| {
                objects.iter().any(|object| {
                    object.get("id").and_then(Value::as_u64) == Some(u64::from(card_id))
                        && object
                            .pointer("/info/params/Profile/0/index")
                            .and_then(Value::as_u64)
                            == Some(u64::from(profile_index))
                })
            })
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "PipeWire did not confirm Bluetooth card {card_id} profile {profile_index}"
    ))
}

fn opus_format(channels: u16) -> AudioFormat {
    AudioFormat::new(OPUS_CLOCK_HZ, channels).expect("fixed Opus format")
}

fn frame_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms =
        (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt();
    if rms.is_finite() { rms.min(1.0) } else { 0.0 }
}

fn backend(error: impl std::fmt::Display) -> CallAudioError {
    CallAudioError::Backend(error.to_string())
}
