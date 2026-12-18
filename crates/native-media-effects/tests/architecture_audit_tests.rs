//! Independent hexagonal architecture import audit.
//!
//! Reads every Rust source file in `src/domain/` and `src/application/` and
//! fails if any forbidden infrastructure or OS dependency leaks inward.

use std::fs;
use std::path::Path;

fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn domain_layer_has_zero_infrastructure_or_os_imports() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let domain_dir = manifest_dir.join("src/domain");
    let mut files = Vec::new();
    collect_rs_files(&domain_dir, &mut files);
    assert!(!files.is_empty(), "domain directory must contain .rs files");

    let forbidden = [
        "sonora",
        "wgpu",
        "objc2",
        "bgmatte",
        "ort::",
        "tract_onnx",
        "tract_core",
        "tract_hir",
        "image::",
        "fast_image_resize",
        "superiorteams_media_core",
        "superiorteams_media_engine",
        "tokio",
        "gpui",
        "cfg(target_os",
        "unsafe ",
    ];

    for file in files {
        let content = fs::read_to_string(&file).expect("read file");
        for token in &forbidden {
            assert!(
                !content.contains(token),
                "Hexagonal violation: domain file {} contains forbidden token `{token}`",
                file.display()
            );
        }
    }
}

#[test]
fn application_layer_has_zero_concrete_adapter_imports() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let app_dir = manifest_dir.join("src/application");
    let mut files = Vec::new();
    collect_rs_files(&app_dir, &mut files);
    assert!(
        !files.is_empty(),
        "application directory must contain .rs files"
    );

    let forbidden = [
        "crate::adapters",
        "crate::bootstrap",
        "sonora",
        "wgpu",
        "objc2",
        "bgmatte",
        "ort::",
        "tract_onnx",
        "tract_core",
        "tract_hir",
        "image::",
        "fast_image_resize",
        "tokio",
        "gpui",
        "cfg(target_os",
        "unsafe ",
    ];

    for file in files {
        let content = fs::read_to_string(&file).expect("read file");
        for token in &forbidden {
            assert!(
                !content.contains(token),
                "Hexagonal violation: application file {} contains forbidden token `{token}`",
                file.display()
            );
        }
    }
}

#[test]
fn production_src_contains_no_cfg_test_modules_or_todos() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest_dir.join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);

    let forbidden = ["#[cfg(test)]", "todo!(", "unimplemented!("];
    for file in files {
        let content = fs::read_to_string(&file).expect("read file");
        for token in &forbidden {
            assert!(
                !content.contains(token),
                "Policy violation: {} contains `{token}`",
                file.display()
            );
        }
    }
}
