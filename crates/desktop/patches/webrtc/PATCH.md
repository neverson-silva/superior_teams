# WebRTC.rs API patch

This directory carries the published WebRTC.rs 0.21.4 library source and its
MIT/Apache licenses. It is selected through the desktop crate's
`[patch.crates-io]` entry.

The only code change from the published source is a set of public reexports in
`src/peer_connection/mod.rs` for codec, encoding, feedback and header-extension
types already used in public WebRTC.rs method signatures. No transport,
protocol, driver, socket, timer, or media behavior is changed. This keeps the
application dependent on the async `webrtc` API while `rtc` remains its
internal protocol-core dependency.

Remove this local patch when an official WebRTC.rs release exposes the same
types. Preserve the upstream license files and review upstream changes before
refreshing this copy.
