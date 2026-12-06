#![cfg(target_os = "linux")]

use superiorteams_media_engine_lab::linux_benchmark::{
    BoundedMetricSamples, BoundedNativeFormats, MAX_BENCHMARK_NATIVE_FORMAT_LABEL_BYTES,
    MAX_BENCHMARK_NATIVE_FORMATS, MAX_BENCHMARK_RETAINED_SAMPLES, distribution, percentile,
};

#[test]
fn percentile_reports_nearest_rank_samples() {
    assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.50), 2.0);
    assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 0.95), 4.0);
}

#[test]
fn empty_sample_distribution_has_null_percentiles() {
    let result = distribution(&[]);
    assert_eq!(result["count"], 0);
    assert_eq!(result["sample_count"], 0);
    assert!(result["p50"].is_null());
    assert!(result["p95"].is_null());
}

#[test]
fn short_benchmark_keeps_exact_percentiles_and_aggregates() {
    let result = distribution(&[1.0, 2.0, 3.0, 4.0]);

    assert_eq!(result["count"], 4);
    assert_eq!(result["sample_count"], 4);
    assert_eq!(result["percentiles_estimated"], false);
    assert_eq!(result["p50"], 2.0);
    assert_eq!(result["p95"], 4.0);
    assert_eq!(result["minimum"], 1.0);
    assert_eq!(result["mean"], 2.5);
    assert_eq!(result["max"], 4.0);
}

#[test]
fn long_soak_uses_a_bounded_reservoir_and_exact_running_extrema() {
    let mut samples = BoundedMetricSamples::default();
    for value in 1..=100_000 {
        samples.observe(f64::from(value));
    }

    let result = samples.summary();
    assert_eq!(
        samples.retained_sample_count(),
        MAX_BENCHMARK_RETAINED_SAMPLES
    );
    assert_eq!(result["count"], 100_000);
    assert_eq!(result["sample_count"], MAX_BENCHMARK_RETAINED_SAMPLES);
    assert_eq!(result["percentiles_estimated"], true);
    assert_eq!(result["minimum"], 1.0);
    assert_eq!(result["mean"], 50_000.5);
    assert_eq!(result["max"], 100_000.0);
    assert!((45_000.0..=55_000.0).contains(&result["p50"].as_f64().unwrap()));
    assert!((90_000.0..=99_500.0).contains(&result["p95"].as_f64().unwrap()));
}

#[test]
fn non_finite_samples_are_counted_but_do_not_corrupt_latency_statistics() {
    let mut samples = BoundedMetricSamples::default();
    samples.observe(4.0);
    samples.observe(f64::NAN);
    samples.observe(f64::INFINITY);

    let result = samples.summary();
    assert_eq!(result["count"], 1);
    assert_eq!(result["sample_count"], 1);
    assert_eq!(result["invalid_observations"], 2);
    assert_eq!(result["mean"], 4.0);
    assert_eq!(result["minimum"], 4.0);
    assert_eq!(result["max"], 4.0);
}

#[test]
fn finite_extreme_observations_do_not_overflow_the_running_mean() {
    let mut samples = BoundedMetricSamples::default();
    samples.observe(f64::MAX);
    samples.observe(f64::MAX);

    let mean = samples.summary()["mean"].as_f64().unwrap();
    assert!(mean.is_finite());
    assert!((mean / f64::MAX - 1.0).abs() <= f64::EPSILON);

    let mut opposite = BoundedMetricSamples::default();
    opposite.observe(-f64::MAX);
    opposite.observe(f64::MAX);
    assert_eq!(opposite.summary()["mean"], 0.0);
}

#[test]
fn native_format_inventory_stays_bounded_and_reports_unretained_modes() {
    let mut formats = BoundedNativeFormats::default();
    for index in 0..MAX_BENCHMARK_NATIVE_FORMATS {
        formats.observe(format!("camera-mode-{index}"));
    }
    formats.observe("camera-mode-overflow-1".to_owned());
    formats.observe("camera-mode-overflow-2".to_owned());
    formats.observe("camera-mode-0".to_owned());

    assert_eq!(
        formats.retained_formats().len(),
        MAX_BENCHMARK_NATIVE_FORMATS
    );
    assert_eq!(formats.unretained_observations(), 2);
}

#[test]
fn native_format_labels_have_a_fixed_utf8_safe_byte_limit() {
    let mut formats = BoundedNativeFormats::default();
    formats.observe("格式".repeat(100));

    let retained = formats.retained_formats();
    assert_eq!(retained.len(), 1);
    assert!(retained[0].len() <= MAX_BENCHMARK_NATIVE_FORMAT_LABEL_BYTES);
    assert!(retained[0].ends_with("..."));
    assert_eq!(formats.truncated_labels_retained(), 1);
}
