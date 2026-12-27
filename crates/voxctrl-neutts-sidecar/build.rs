//! Builds NeuTTS (native/CMakeLists.txt) and links it, and lists the files the
//! sidecar carries inside itself. The first build takes a few minutes and
//! downloads the sources; later ones reuse it.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=native/CMakeLists.txt");
    println!("cargo:rerun-if-env-changed=VOXCTRL_NEUTTS_DIR");
    println!("cargo:rustc-check-cfg=cfg(neutts)");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // On Windows NeuTTS builds only with clang-cl and the static C runtime,
    // which Rust's default does not mix with; not done yet.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        std::fs::write(out.join("embedded.rs"), "&[]").unwrap();
        return;
    }

    let mut config = cmake::Config::new("native");
    // Always optimized: a debug build speaks far slower than real time.
    config.profile("Release").build_target("neutts");
    config.define("VOXCTRL_NEUTTS_DIR", std::env::var("VOXCTRL_NEUTTS_DIR").unwrap_or_default());
    let build = config.build().join("build");

    // The archives need each other in no single order, hence the group.
    let mut archives = files(&build, &|p| p.extension().is_some_and(|x| x == "a"));
    archives.sort();
    assert!(archives.iter().any(|p| p.ends_with("libneutts.a")), "NeuTTS built no libneutts.a");
    println!("cargo:rustc-link-arg=-Wl,--start-group");
    for archive in archives {
        println!("cargo:rustc-link-arg={}", archive.display());
    }
    println!("cargo:rustc-link-arg=-Wl,--end-group");
    for lib in ["stdc++", "m", "pthread", "dl"] {
        println!("cargo:rustc-link-arg=-l{lib}");
    }
    println!("cargo:rustc-cfg=neutts");

    let embed = build.join("embed");
    let mut embedded = files(&embed, &|_| true);
    embedded.sort();
    let entries: String = embedded
        .iter()
        .map(|p| {
            let name = p.strip_prefix(&embed).unwrap().to_str().unwrap();
            format!("    ({name:?}, include_bytes!({:?})),\n", p.to_str().unwrap())
        })
        .collect();
    std::fs::write(out.join("embedded.rs"), format!("&[\n{entries}]")).unwrap();
}

fn files(dir: &Path, wanted: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path, wanted));
        } else if wanted(&path) {
            found.push(path);
        }
    }
    found
}
