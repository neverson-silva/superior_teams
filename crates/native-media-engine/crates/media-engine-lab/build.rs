use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=macos/Info.plist");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
        let info_plist = manifest_dir.join("macos/Info.plist");
        println!(
            "cargo:rustc-link-arg-bin=media-engine-lab=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            info_plist.display()
        );
    }
}
