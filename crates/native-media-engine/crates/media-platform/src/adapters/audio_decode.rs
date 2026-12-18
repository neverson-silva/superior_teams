use std::path::{Path, PathBuf};

use super::NativePlatformAdapters;
use superiorteams_media_application::ports::audio_decode::{
    AudioDecodePort, StreamingAudioDecoder, StreamingPacketAudioDecoder,
};
use superiorteams_media_core::audio::{
    AacAudioDecoderConfig, AudioFormat, AudioStreamInfo, MAX_AUDIO_CHANNELS,
};
use symphonia::core::{
    audio::{Channels, SampleBuffer},
    codecs::{CODEC_TYPE_AAC, CodecParameters, Decoder, DecoderOptions},
    errors::Error as SymphoniaError,
    formats::{FormatOptions, FormatReader, Packet, SeekMode, SeekTo},
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
    units::{Time, TimeBase},
};

/// Upper bound on frames decoded from a single audio packet to prevent a
/// malformed container packet from causing a large single-packet allocation.
const MAX_PACKET_FRAMES: usize = 65_536;

type OpenedSymphoniaTrack = (
    Box<dyn FormatReader>,
    u32,
    CodecParameters,
    Box<dyn Decoder>,
);

impl AudioDecodePort for NativePlatformAdapters {
    fn open_file_decoder(&self, path: &Path) -> Result<Box<dyn StreamingAudioDecoder>, String> {
        SymphoniaFileDecoder::open(path).map(|decoder| Box::new(decoder) as _)
    }

    fn open_aac_packet_decoder(
        &self,
        config: &AacAudioDecoderConfig,
    ) -> Result<Box<dyn StreamingPacketAudioDecoder>, String> {
        SymphoniaAacPacketDecoder::open(config).map(|decoder| Box::new(decoder) as _)
    }
}

struct SymphoniaFileDecoder {
    path: PathBuf,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    info: AudioStreamInfo,
    sample_buffer: Option<SampleBuffer<f32>>,
    sample_offset: usize,
    pending_skip_frames: usize,
}

impl SymphoniaFileDecoder {
    fn open(path: &Path) -> Result<Self, String> {
        let (mut format, track_id, codec_params, mut decoder) = open_symphonia_track(path)?;
        let time_base = codec_params.time_base;
        let mut sample_rate = codec_params.sample_rate.unwrap_or_default();
        let mut channels = codec_params
            .channels
            .map(|channels| {
                u16::try_from(channels.count())
                    .ok()
                    .filter(|&count| count > 0 && count <= MAX_AUDIO_CHANNELS)
                    .ok_or_else(|| {
                        format!(
                            "Audio channel count {} exceeds supported maximum of {MAX_AUDIO_CHANNELS}",
                            channels.count()
                        )
                    })
            })
            .transpose()?;

        let mut duration_ms = duration_from_params(&codec_params, sample_rate);

        let mut sample_buffer: Option<SampleBuffer<f32>> = None;
        if sample_rate == 0 || channels.is_none() {
            let mut decoded_first = None;
            while let Some(packet) = next_track_packet(format.as_mut(), track_id)? {
                match decoder.decode(&packet) {
                    Ok(decoded) => {
                        let spec = *decoded.spec();
                        if sample_rate == 0 {
                            sample_rate = spec.rate;
                        }
                        let packet_channels = u16::try_from(spec.channels.count())
                            .ok()
                            .filter(|&count| count > 0 && count <= MAX_AUDIO_CHANNELS)
                            .ok_or_else(|| {
                                format!(
                                    "Audio channel count {} exceeds supported maximum of {MAX_AUDIO_CHANNELS}",
                                    spec.channels.count()
                                )
                            })?;
                        if channels.is_none() {
                            channels = Some(packet_channels);
                        }
                        if sample_rate == 0 {
                            return Err(
                                "Audio file contains an invalid zero sample rate".to_owned()
                            );
                        }
                        if decoded.frames() > MAX_PACKET_FRAMES
                            || decoded.capacity() > MAX_PACKET_FRAMES
                        {
                            return Err("Audio packet exceeded the bounded frame limit".to_owned());
                        }
                        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                        buf.copy_interleaved_ref(decoded);
                        decoded_first = Some(buf);
                        break;
                    }
                    Err(SymphoniaError::DecodeError(_)) => continue,
                    Err(error) => return Err(format!("Could not decode audio packet: {error}")),
                }
            }
            sample_buffer = decoded_first;
        }

        let channels = channels.unwrap_or_default();
        let audio_format = AudioFormat::new(sample_rate, channels)
            .map_err(|error| format!("Unsupported audio format: {error}"))?;

        if duration_ms.is_none() {
            duration_ms = duration_from_params(&codec_params, sample_rate);
        }
        if duration_ms.is_none() {
            let scanned_ms = scan_stream_duration_ms(path, track_id, time_base, sample_rate)?;
            if scanned_ms > 0 {
                duration_ms = Some(scanned_ms);
            }
        }

        Ok(Self {
            path: path.to_path_buf(),
            format,
            decoder,
            track_id,
            time_base,
            info: AudioStreamInfo {
                format: audio_format,
                duration_ms: duration_ms.unwrap_or(0),
            },
            sample_buffer,
            sample_offset: 0,
            pending_skip_frames: 0,
        })
    }

    fn decode_next_packet_into_staging(&mut self) -> Result<bool, String> {
        let expected_rate = self.info.format.sample_rate_hz();
        let expected_channels = usize::from(self.info.format.channels());

        loop {
            let Some(packet) = next_track_packet(self.format.as_mut(), self.track_id)? else {
                return Ok(false);
            };
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(error) => return Err(format!("Could not decode audio packet: {error}")),
            };
            let spec = *decoded.spec();
            if spec.rate != expected_rate || spec.channels.count() != expected_channels {
                return Err("Audio format changes within the selected track".to_owned());
            }
            let frames = decoded.frames();
            if frames == 0 {
                continue;
            }
            if frames > MAX_PACKET_FRAMES || decoded.capacity() > MAX_PACKET_FRAMES {
                return Err("Audio packet exceeded the bounded frame limit".to_owned());
            }
            let required_samples = decoded
                .capacity()
                .checked_mul(expected_channels)
                .ok_or_else(|| "Decoded audio packet size overflowed".to_owned())?;
            let needs_realloc = self
                .sample_buffer
                .as_ref()
                .is_none_or(|buf| buf.capacity() < required_samples);
            if needs_realloc {
                self.sample_buffer =
                    Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
            }
            let buf = self
                .sample_buffer
                .as_mut()
                .expect("sample buffer was just initialized");
            buf.clear();
            buf.copy_interleaved_ref(decoded);
            self.sample_offset = 0;

            if self.pending_skip_frames > 0 {
                let packet_frames = buf.samples().len() / expected_channels;
                let skip = self.pending_skip_frames.min(packet_frames);
                self.sample_offset = skip * expected_channels;
                self.pending_skip_frames -= skip;
                if self.sample_offset >= buf.samples().len() {
                    continue;
                }
            }
            return Ok(true);
        }
    }

    fn reopen_and_skip_to(&mut self, position_ms: u64) -> Result<u64, String> {
        let (format, track_id, codec_params, decoder) = open_symphonia_track(&self.path)?;
        self.format = format;
        self.track_id = track_id;
        self.time_base = codec_params.time_base;
        self.decoder = decoder;
        self.sample_offset = 0;
        if let Some(buf) = self.sample_buffer.as_mut() {
            buf.clear();
        }
        self.pending_skip_frames = 0;

        if position_ms == 0 {
            return Ok(0);
        }
        let target_frames = (u128::from(position_ms)
            * u128::from(self.info.format.sample_rate_hz())
            / 1_000) as u64;
        let mut skipped_frames = 0_u64;
        while skipped_frames < target_frames {
            let Some(packet) = next_track_packet(self.format.as_mut(), self.track_id)? else {
                return Ok(self.info.duration_ms.min(position_ms));
            };
            let packet_frames = timestamp_to_frames(
                packet.dur,
                self.time_base,
                self.info.format.sample_rate_hz(),
            );
            if skipped_frames.saturating_add(packet_frames) <= target_frames {
                skipped_frames = skipped_frames.saturating_add(packet_frames);
                continue;
            }
            // This packet straddles the target position; decode this single packet
            // and trim its leading frames.
            if let Ok(decoded) = self.decoder.decode(&packet) {
                let spec = *decoded.spec();
                let channels = usize::from(self.info.format.channels());
                if spec.rate == self.info.format.sample_rate_hz()
                    && spec.channels.count() == channels
                    && decoded.frames() <= MAX_PACKET_FRAMES
                    && decoded.capacity() <= MAX_PACKET_FRAMES
                {
                    let Some(required) = decoded.capacity().checked_mul(channels) else {
                        return Err("Decoded audio packet size overflowed".to_owned());
                    };
                    if self
                        .sample_buffer
                        .as_ref()
                        .is_none_or(|buf| buf.capacity() < required)
                    {
                        self.sample_buffer =
                            Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
                    }
                    let buf = self.sample_buffer.as_mut().expect("sample buffer ready");
                    buf.clear();
                    buf.copy_interleaved_ref(decoded);
                    let remaining_skip =
                        usize::try_from(target_frames.saturating_sub(skipped_frames))
                            .unwrap_or(usize::MAX);
                    let decoded_frames = buf.samples().len() / channels;
                    let skip = remaining_skip.min(decoded_frames);
                    self.sample_offset = skip * channels;
                }
            }
            break;
        }
        Ok(position_ms)
    }
}

impl StreamingAudioDecoder for SymphoniaFileDecoder {
    fn info(&self) -> AudioStreamInfo {
        self.info
    }

    fn read_interleaved(&mut self, output: &mut [f32]) -> Result<usize, String> {
        let channels = usize::from(self.info.format.channels());
        let max_samples = (output.len() / channels) * channels;
        if max_samples == 0 {
            return Ok(0);
        }

        let mut written = 0;
        while written < max_samples {
            let available = self.sample_buffer.as_ref().map_or(0, |buf| {
                buf.samples().len().saturating_sub(self.sample_offset)
            });
            if available > 0 {
                let buf = self.sample_buffer.as_ref().expect("buffer has samples");
                let take = available.min(max_samples - written);
                let aligned_take = (take / channels) * channels;
                if aligned_take == 0 {
                    break;
                }
                output[written..written + aligned_take].copy_from_slice(
                    &buf.samples()[self.sample_offset..self.sample_offset + aligned_take],
                );
                self.sample_offset += aligned_take;
                written += aligned_take;
                continue;
            }
            if !self.decode_next_packet_into_staging()? {
                break;
            }
        }
        Ok(written)
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<u64, String> {
        let clamped_ms = if self.info.duration_ms > 0 {
            position_ms.min(self.info.duration_ms)
        } else {
            position_ms
        };
        self.sample_offset = 0;
        if let Some(buf) = self.sample_buffer.as_mut() {
            buf.clear();
        }
        self.pending_skip_frames = 0;
        self.decoder.reset();

        let seek_time = Time::new(clamped_ms / 1_000, (clamped_ms % 1_000) as f64 / 1_000.0);
        match self.format.seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time: seek_time,
                track_id: Some(self.track_id),
            },
        ) {
            Ok(seeked) => {
                if seeked.required_ts > seeked.actual_ts {
                    let delta_ts = seeked.required_ts - seeked.actual_ts;
                    self.pending_skip_frames = usize::try_from(timestamp_to_frames(
                        delta_ts,
                        self.time_base,
                        self.info.format.sample_rate_hz(),
                    ))
                    .unwrap_or(0);
                }
                let landed_ms = timestamp_to_ms(
                    seeked.required_ts,
                    self.time_base,
                    self.info.format.sample_rate_hz(),
                )
                .unwrap_or(clamped_ms);
                Ok(if self.info.duration_ms > 0 {
                    landed_ms.min(self.info.duration_ms)
                } else {
                    landed_ms
                })
            }
            Err(SymphoniaError::SeekError(_)) => self.reopen_and_skip_to(clamped_ms),
            Err(error) => Err(format!("Could not seek audio stream: {error}")),
        }
    }
}

struct SymphoniaAacPacketDecoder {
    decoder: Box<dyn Decoder>,
    format: AudioFormat,
    sample_buffer: Option<SampleBuffer<f32>>,
    valid_samples: usize,
}

impl SymphoniaAacPacketDecoder {
    fn open(config: &AacAudioDecoderConfig) -> Result<Self, String> {
        if config.audio_object_type != 2 {
            return Err(format!(
                "AAC object type {} in video attachments is unsupported (AAC-LC required)",
                config.audio_object_type
            ));
        }
        let channel_mask = match config.channel_configuration {
            1 => Channels::FRONT_LEFT,
            2 => Channels::FRONT_LEFT | Channels::FRONT_RIGHT,
            3 => Channels::FRONT_LEFT | Channels::FRONT_RIGHT | Channels::FRONT_CENTRE,
            4 => {
                Channels::FRONT_LEFT
                    | Channels::FRONT_RIGHT
                    | Channels::FRONT_CENTRE
                    | Channels::REAR_CENTRE
            }
            5 => {
                Channels::FRONT_LEFT
                    | Channels::FRONT_RIGHT
                    | Channels::FRONT_CENTRE
                    | Channels::REAR_LEFT
                    | Channels::REAR_RIGHT
            }
            6 => {
                Channels::FRONT_LEFT
                    | Channels::FRONT_RIGHT
                    | Channels::FRONT_CENTRE
                    | Channels::LFE1
                    | Channels::REAR_LEFT
                    | Channels::REAR_RIGHT
            }
            7 => {
                Channels::FRONT_LEFT
                    | Channels::FRONT_RIGHT
                    | Channels::FRONT_CENTRE
                    | Channels::LFE1
                    | Channels::REAR_LEFT
                    | Channels::REAR_RIGHT
                    | Channels::SIDE_LEFT
                    | Channels::SIDE_RIGHT
            }
            _ => return Err("The MP4 AAC track has an unsupported channel layout".to_owned()),
        };
        let extra_data = Box::from([
            (config.audio_object_type << 3) | (config.sampling_frequency_index >> 1),
            ((config.sampling_frequency_index & 1) << 7) | (config.channel_configuration << 3),
        ]);
        let mut codec_params = CodecParameters::new();
        codec_params
            .for_codec(CODEC_TYPE_AAC)
            .with_sample_rate(config.sample_rate_hz)
            .with_channels(channel_mask)
            .with_extra_data(extra_data);
        let decoder = symphonia::default::get_codecs()
            .make(&codec_params, &DecoderOptions::default())
            .map_err(|error| format!("Could not initialize MP4 AAC decoder: {error}"))?;
        let format = AudioFormat::new(
            config.sample_rate_hz,
            u16::from(config.channel_configuration),
        )
        .map_err(|_| "The MP4 AAC track has an invalid sample rate or channel count".to_owned())?;
        Ok(Self {
            decoder,
            format,
            sample_buffer: None,
            valid_samples: 0,
        })
    }
}

impl StreamingPacketAudioDecoder for SymphoniaAacPacketDecoder {
    fn format(&self) -> AudioFormat {
        self.format
    }

    fn decode_packet(
        &mut self,
        timestamp: u64,
        duration: u64,
        bytes: &[u8],
    ) -> Result<&[f32], String> {
        let packet = Packet::new_from_slice(0, timestamp, duration, bytes);
        let decoded = self
            .decoder
            .decode(&packet)
            .map_err(|error| format!("Could not decode MP4 AAC sample: {error}"))?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        self.format = AudioFormat::new(spec.rate, channels as u16)
            .map_err(|_| "MP4 AAC decoder produced an invalid audio format".to_owned())?;
        if decoded.frames() > MAX_PACKET_FRAMES || decoded.capacity() > MAX_PACKET_FRAMES {
            return Err("MP4 AAC sample exceeded the bounded frame limit".to_owned());
        }
        let required_samples = decoded
            .capacity()
            .checked_mul(channels)
            .ok_or_else(|| "Decoded MP4 AAC sample size overflowed".to_owned())?;
        if self
            .sample_buffer
            .as_ref()
            .is_none_or(|buf| buf.capacity() < required_samples)
        {
            self.sample_buffer = Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
        }
        let buf = self
            .sample_buffer
            .as_mut()
            .expect("AAC sample buffer initialized");
        buf.clear();
        buf.copy_interleaved_ref(decoded);
        self.valid_samples = buf.samples().len();
        Ok(&buf.samples()[..self.valid_samples])
    }

    fn reset(&mut self) {
        self.decoder.reset();
        self.valid_samples = 0;
        if let Some(buf) = self.sample_buffer.as_mut() {
            buf.clear();
        }
    }
}

fn open_symphonia_track(path: &Path) -> Result<OpenedSymphoniaTrack, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|error| format!("Could not inspect audio file: {error}"))?;
    let format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "Audio file has no default track".to_owned())?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|error| format!("Unsupported audio codec: {error}"))?;
    Ok((format, track_id, codec_params, decoder))
}

fn next_track_packet(
    format: &mut dyn FormatReader,
    track_id: u32,
) -> Result<Option<Packet>, String> {
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(error))
                if error.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                return Ok(None);
            }
            Err(SymphoniaError::ResetRequired) => {
                return Err("Chained audio streams are not supported".to_owned());
            }
            Err(error) => return Err(format!("Could not read audio packet: {error}")),
        };
        if packet.track_id() == track_id {
            return Ok(Some(packet));
        }
    }
}

fn duration_from_params(codec_params: &CodecParameters, sample_rate: u32) -> Option<u64> {
    let n_frames = codec_params.n_frames?;
    timestamp_to_ms(n_frames, codec_params.time_base, sample_rate)
}

fn timestamp_to_ms(ts: u64, time_base: Option<TimeBase>, sample_rate: u32) -> Option<u64> {
    if let Some(tb) = time_base {
        let time = tb.calc_time(ts);
        let millis = time
            .seconds
            .saturating_mul(1_000)
            .saturating_add((time.frac * 1_000.0).round() as u64);
        return Some(millis);
    }
    if sample_rate > 0 {
        return Some((u128::from(ts) * 1_000 / u128::from(sample_rate)) as u64);
    }
    None
}

fn timestamp_to_frames(ts: u64, time_base: Option<TimeBase>, sample_rate: u32) -> u64 {
    if let Some(tb) = time_base {
        let numerator = u128::from(ts)
            .saturating_mul(u128::from(tb.numer))
            .saturating_mul(u128::from(sample_rate));
        return (numerator / u128::from(tb.denom.max(1))) as u64;
    }
    ts
}

fn scan_stream_duration_ms(
    path: &Path,
    track_id: u32,
    time_base: Option<TimeBase>,
    sample_rate: u32,
) -> Result<u64, String> {
    let (mut format, _, _, _) = open_symphonia_track(path)?;
    let mut max_end_ts = 0_u64;
    let mut accumulated_dur = 0_u64;
    while let Some(packet) = next_track_packet(format.as_mut(), track_id)? {
        accumulated_dur = accumulated_dur.saturating_add(packet.dur);
        max_end_ts = max_end_ts.max(packet.ts.saturating_add(packet.dur));
    }
    let total_ts = max_end_ts.max(accumulated_dur);
    Ok(timestamp_to_ms(total_ts, time_base, sample_rate).unwrap_or(0))
}
