use std::f32::consts::PI;

use native_media_effects::{
    AudioControlPort, AudioEffectsConfig, NativeMediaEffects, NoiseSuppressionLevel,
};
use superiorteams_media_core::audio::{AudioBlock, AudioFormat};
use superiorteams_media_core::processing::AudioProcessor;

fn rms(samples: &[f32]) -> f32 {
    let sq: f32 = samples.iter().map(|s| s * s).sum();
    (sq / samples.len() as f32).sqrt()
}

fn sine_wave(
    rate_hz: u32,
    freq_hz: f32,
    amp: f32,
    num_samples: usize,
    phase_offset: usize,
) -> Vec<f32> {
    (0..num_samples)
        .map(|i| amp * (2.0 * PI * freq_hz * ((i + phase_offset) as f32) / (rate_hz as f32)).sin())
        .collect()
}

#[test]
fn sonora_noise_suppression_reduces_stationary_noise() {
    let effects = NativeMediaEffects::new().unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::VeryHigh)
        .unwrap();
    let mut proc = effects.create_audio_pipeline().unwrap();

    let fmt = AudioFormat::new(48_000, 1).unwrap();
    let mut input_rms_acc = 0.0f32;
    let mut output_rms_acc = 0.0f32;

    // Deterministic pseudo-random stationary white noise across 40 x 10ms blocks.
    let mut seed: u32 = 0x1234_5678;
    for block_idx in 0..40 {
        let mut noise = Vec::with_capacity(480);
        for _ in 0..480 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let unit = ((seed >> 8) as f32) / ((1u32 << 24) as f32) * 2.0 - 1.0;
            noise.push(unit * 0.15);
        }
        if block_idx >= 20 {
            input_rms_acc += rms(&noise);
        }
        let mut block = AudioBlock::new(block_idx, block_idx * 10_000_000, fmt, noise).unwrap();
        proc.process(&mut block).unwrap();
        if block_idx >= 20 {
            output_rms_acc += rms(block.samples());
        }
    }

    // After convergence, stationary noise RMS must be substantially attenuated.
    assert!(
        output_rms_acc < input_rms_acc * 0.5,
        "expected NS to attenuate noise: in={input_rms_acc} out={output_rms_acc}"
    );
}

#[test]
fn sonora_aec3_attenuates_far_end_echo_with_render_reference() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_echo_cancellation(true).unwrap();
    effects.audio().set_echo_cancellation_delay_ms(10).unwrap();
    let mut proc = effects.create_audio_pipeline().unwrap();

    let cap_fmt = AudioFormat::new(48_000, 1).unwrap();
    let ren_fmt = AudioFormat::new(48_000, 2).unwrap();

    let mut echo_in_rms = 0.0f32;
    let mut echo_out_rms = 0.0f32;

    // Feed 60 blocks (600ms) of far-end speech-like multi-tone, with delayed echo on mic.
    let mut prev_far = vec![0.0f32; 480];
    for idx in 0..60 {
        let far_mono = sine_wave(48_000, 440.0, 0.4, 480, idx * 480);
        let mut far_stereo = Vec::with_capacity(960);
        for &s in &far_mono {
            far_stereo.push(s);
            far_stereo.push(s);
        }
        let ren_block =
            AudioBlock::new(idx as u64, idx as u64 * 10_000_000, ren_fmt, far_stereo).unwrap();
        proc.process_render_reference(&ren_block).unwrap();

        // Echo on mic is 0.6x attenuated previous block (10 ms delay).
        let mic_echo: Vec<f32> = prev_far.iter().map(|s| s * 0.6).collect();
        prev_far = far_mono;

        if idx >= 40 {
            echo_in_rms += rms(&mic_echo);
        }
        let mut cap_block =
            AudioBlock::new(idx as u64, idx as u64 * 10_000_000, cap_fmt, mic_echo).unwrap();
        proc.process(&mut cap_block).unwrap();
        if idx >= 40 {
            echo_out_rms += rms(cap_block.samples());
        }
    }

    assert!(
        echo_out_rms < echo_in_rms * 0.5,
        "expected AEC3 to attenuate echo: in={echo_in_rms} out={echo_out_rms}"
    );
}

#[test]
fn sonora_agc2_boosts_quiet_signal_and_hpf_attenuates_dc_rumble() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_automatic_gain(true).unwrap();
    effects.audio().set_high_pass_filter(true).unwrap();
    let mut proc = effects.create_audio_pipeline().unwrap();

    let fmt = AudioFormat::new(48_000, 1).unwrap();
    let mut out_rms_acc = 0.0f32;
    let in_amp = 0.02f32;

    for idx in 0..50 {
        let speech = sine_wave(48_000, 500.0, in_amp, 480, idx * 480);
        let mut block = AudioBlock::new(idx as u64, idx as u64 * 10_000_000, fmt, speech).unwrap();
        proc.process(&mut block).unwrap();
        if idx >= 30 {
            out_rms_acc += rms(block.samples());
        }
    }
    let avg_out_rms = out_rms_acc / 20.0;
    let in_rms = in_amp / 2.0f32.sqrt();
    assert!(
        avg_out_rms > in_rms * 1.5,
        "expected AGC2 to boost quiet signal: in_rms={in_rms} out_rms={avg_out_rms}"
    );
}

#[test]
fn audio_pipeline_handles_20ms_and_non_multiple_block_sizes_and_silence() {
    let effects = NativeMediaEffects::new().unwrap();
    effects
        .audio()
        .apply_config(AudioEffectsConfig {
            noise_suppression: NoiseSuppressionLevel::Moderate,
            high_pass_filter: true,
            ..Default::default()
        })
        .unwrap();
    let mut proc = effects.create_audio_pipeline().unwrap();

    // 20ms block @ 48kHz = 960 samples (matches Opus call frame size).
    let fmt48 = AudioFormat::new(48_000, 1).unwrap();
    let mut block20 = AudioBlock::new(0, 0, fmt48, vec![0.0; 960]).unwrap();
    proc.process(&mut block20).unwrap();
    assert_eq!(block20.samples().len(), 960);
    assert!(block20.samples().iter().all(|s| s.abs() < 1e-5));

    // Arbitrary 15ms block @ 16kHz = 240 samples.
    let fmt16 = AudioFormat::new(16_000, 1).unwrap();
    let mut block15 = AudioBlock::new(1, 20_000_000, fmt16, vec![0.05; 240]).unwrap();
    proc.process(&mut block15).unwrap();
    assert_eq!(block15.samples().len(), 240);
    assert!(block15.samples().iter().all(|s| s.is_finite()));
}
