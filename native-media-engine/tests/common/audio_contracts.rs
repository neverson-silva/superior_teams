use superiorteams_media_core::audio::{
    AudioBlock, AudioBlockError, AudioBlockQueue, AudioBlockQueueError,
    AudioBlockQueuePushErrorKind, AudioFormat, AudioFormatConverter,
};

fn format(channels: u16) -> AudioFormat {
    AudioFormat::new(48_000, channels).unwrap()
}

fn block(sequence: u64, samples: Vec<f32>) -> AudioBlock {
    AudioBlock::new(sequence, sequence * 10_000, format(2), samples).unwrap()
}

#[test]
fn format_requires_nonzero_sample_rate_and_channel_count() {
    assert_eq!(AudioFormat::new(0, 2), Err(AudioBlockError::ZeroSampleRate));
    assert_eq!(
        AudioFormat::new(48_000, 0),
        Err(AudioBlockError::ZeroChannels)
    );
}

#[test]
fn interleaved_block_preserves_format_clock_sequence_and_frame_count() {
    let audio = AudioBlock::new(7, 123_456, format(2), vec![0.1, -0.1, 0.2, -0.2]).unwrap();

    assert_eq!(
        audio.metadata(),
        superiorteams_media_core::audio::AudioBlockMetadata {
            sequence: 7,
            timestamp_ns: 123_456,
            format: format(2),
            frames_per_channel: 2,
        }
    );
    assert_eq!(audio.samples(), &[0.1, -0.1, 0.2, -0.2]);
}

#[test]
fn block_rejects_empty_or_partial_interleaved_frame() {
    assert_eq!(
        AudioBlock::new(0, 0, format(2), Vec::new()).err(),
        Some(AudioBlockError::EmptySamples)
    );
    assert_eq!(
        AudioBlock::new(0, 0, format(2), vec![0.1]).err(),
        Some(AudioBlockError::IncompleteInterleavedFrame {
            sample_count: 1,
            channels: 2,
        })
    );
}

#[test]
fn queue_rejects_zero_capacity_and_zero_block_limit() {
    assert_eq!(
        AudioBlockQueue::new(0, 8).err(),
        Some(AudioBlockQueueError::ZeroCapacity)
    );
    assert_eq!(
        AudioBlockQueue::new(2, 0).err(),
        Some(AudioBlockQueueError::ZeroMaximumSamplesPerBlock)
    );
}

#[test]
fn queue_is_bounded_fifo_and_returns_overflow_block_for_recycling() {
    let queue = AudioBlockQueue::new(2, 4).unwrap();
    queue.try_push(block(1, vec![1.0, -1.0])).unwrap();
    queue.try_push(block(2, vec![2.0, -2.0])).unwrap();
    let rejected = queue.try_push(block(3, vec![3.0, -3.0])).unwrap_err();

    assert_eq!(rejected.kind, AudioBlockQueuePushErrorKind::Full);
    assert_eq!(rejected.block.metadata().sequence, 3);
    assert_eq!(rejected.block.into_samples(), vec![3.0, -3.0]);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 1);
    assert_eq!(queue.try_pop().unwrap().metadata().sequence, 2);
    assert!(queue.try_pop().is_none());
    assert_eq!(
        queue.metrics(),
        superiorteams_media_core::audio::AudioBlockQueueMetrics {
            accepted: 2,
            overflow: 1,
            oversized_rejected: 0,
            queued: 0,
            capacity: 2,
        }
    );
}

#[test]
fn queue_rejects_oversized_blocks_without_losing_the_sample_allocation() {
    let queue = AudioBlockQueue::new(1, 2).unwrap();
    let rejected = queue
        .try_push(block(4, vec![0.0, 0.1, 0.2, 0.3]))
        .unwrap_err();

    assert_eq!(
        rejected.kind,
        AudioBlockQueuePushErrorKind::BlockTooLarge {
            sample_count: 4,
            maximum: 2,
        }
    );
    assert_eq!(rejected.block.into_samples(), vec![0.0, 0.1, 0.2, 0.3]);
    assert_eq!(queue.metrics().oversized_rejected, 1);
    assert!(queue.is_empty());
}

#[test]
fn queue_and_audio_blocks_are_send_sync_for_platform_workers() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<AudioBlockQueue>();
    assert_send_sync::<AudioBlock>();
}

#[test]
fn format_converter_resamples_and_downmixes_into_caller_storage() {
    let source = format(2);
    let target = AudioFormat::new(16_000, 1).unwrap();
    let converter = AudioFormatConverter::new(source, target);
    let input = [
        1.0, -1.0, 0.25, 0.75, 0.5, -0.5, 0.75, -0.25, 0.0, 0.5, -0.5, 0.0,
    ];
    let required_frames = converter.output_frames(6).unwrap();
    assert_eq!(required_frames, 2);
    let mut output = [f32::NAN; 2];

    let converted_frames = converter.convert_interleaved(&input, &mut output).unwrap();

    assert_eq!(converted_frames, 2);
    assert_eq!(output, [0.0, 0.25]);
}

#[test]
fn format_converter_replicates_mono_when_upsampling_and_upmixing() {
    let source = AudioFormat::new(16_000, 1).unwrap();
    let target = AudioFormat::new(48_000, 2).unwrap();
    let converter = AudioFormatConverter::new(source, target);
    let mut output = [0.0; 12];

    let converted_frames = converter
        .convert_interleaved(&[0.0, 1.0], &mut output)
        .unwrap();

    assert_eq!(converted_frames, 6);
    assert_eq!(
        output,
        [
            0.0,
            0.0,
            1.0 / 3.0,
            1.0 / 3.0,
            2.0 / 3.0,
            2.0 / 3.0,
            1.0,
            1.0,
            1.0,
            1.0,
            1.0,
            1.0,
        ]
    );
}

#[test]
fn format_converter_reports_misaligned_input_and_bounded_output() {
    let converter = AudioFormatConverter::new(format(2), AudioFormat::new(16_000, 1).unwrap());
    assert!(matches!(
        converter.convert_interleaved(&[0.0], &mut [0.0; 2]),
        Err(superiorteams_media_core::audio::AudioFormatConversionError::IncompleteInterleavedFrame { .. })
    ));
    assert!(matches!(
        converter.convert_interleaved(&[0.0; 12], &mut [0.0; 1]),
        Err(superiorteams_media_core::audio::AudioFormatConversionError::OutputTooSmall { .. })
    ));
}
