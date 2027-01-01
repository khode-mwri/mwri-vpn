use std::path::{Path, PathBuf};

fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size(&p);
            } else if let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

/// Bundle guard inside the build itself (no workflow permission needed):
/// when cores have been fetched (CI), every core binary and the licence
/// files must be present and the cores must total at least 40MB, or the
/// build fails instead of producing a hollow Setup.
fn verify_bundle() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let cores = root.join("cores");
    let required = [
        "warp-plus/warp-plus.exe",
        "aether/aether.exe",
        "tor/tor.exe",
        "xray/xray.exe",
    ];
    let fetched = required.iter().any(|rel| cores.join(rel).is_file());
    if !fetched {
        println!("cargo:warning=cores not fetched; bundle guard skipped (dev build)");
        return;
    }
    for rel in required {
        assert!(
            cores.join(rel).is_file(),
            "bundle guard: missing core binary cores/{rel}"
        );
    }
    assert!(
        root.join("cores.lock.json").is_file(),
        "bundle guard: missing cores.lock.json"
    );
    let licence = ["LICENSE", "LICENSE.md", "THIRD_PARTY_NOTICES.md"]
        .iter()
        .any(|name| root.join(name).is_file() || cores.join(name).is_file());
    assert!(licence, "bundle guard: no LICENSE or THIRD_PARTY_NOTICES file");
    let total = dir_size(&cores);
    assert!(
        total >= 40 * 1024 * 1024,
        "bundle guard: cores total {}MB (<40MB), Setup would be hollow",
        total / (1024 * 1024)
    );
}

fn main() {
    verify_bundle();
    tauri_build::build()
}
