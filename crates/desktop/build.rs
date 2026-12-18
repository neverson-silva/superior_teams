use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR"),
    );
    let info_plist = manifest_dir.join("Info.plist");
    println!("cargo:rerun-if-changed={}", info_plist.display());

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // `cargo run` launches the Mach-O executable directly instead of an
        // app bundle. Embed the same privacy metadata used by Dioxus bundling
        // so AVFoundation/TCC can display the camera permission prompt in dev.
        println!(
            "cargo:rustc-link-arg-bin=superior-teams-desktop=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            info_plist.display()
        );
    }
}
