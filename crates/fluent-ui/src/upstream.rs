//! Frozen, generated data from `@fluentui/tokens`.
//!
//! The full source snapshot lives in `data/upstream_snapshot.json`; these
//! compact Rust tables provide allocation-free lookups for native consumers.

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/generated/upstream_tokens.rs"
));

/// Resolves a token from one of the seven upstream theme exports.
///
/// Values are returned as strings so callers can inspect colors, dimensions,
/// CSS shadow expressions, and other upstream values without losing source
/// formatting. Components use the strongly typed semantic projection in
/// [`crate::theme`] instead of looking up tokens during rendering.
pub fn value(theme: UpstreamTheme, name: &str) -> Option<&'static str> {
    token_value(theme, name)
}

/// Returns the generated upstream aliases (`colorNeutralBackground1`, etc.).
pub const fn package_version() -> &'static str {
    UPSTREAM_PACKAGE_VERSION
}

pub const fn git_revision() -> &'static str {
    UPSTREAM_GIT_REVISION
}
