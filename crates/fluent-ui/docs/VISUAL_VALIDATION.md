# Visual Validation

The crate currently has no screenshot baselines, difference images, or
measured comparison report. `fluent-ui-gallery` is a native GPUI surface that
can serve as the deterministic capture target for subsequent validation.

## Proposed capture record

Record the GPUI revision, operating system, display scale, theme ID, component,
variant, state, reference image, actual image, difference image, and any known
platform-specific divergence. Keep app screenshot baselines separate from
these library-owned images.

Until those captures exist, no parity or regression-free claim is made.
