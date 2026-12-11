//! Builds the vendored LibRaw (static) and Graft's shim. zlib's one function LibRaw uses comes
//! from Rust (src/zlib.rs); there are no other optional dependencies.

use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let libraw = root.join("libraw");

    let mut sources = Vec::new();
    collect(&libraw.join("src"), &mut sources);
    // The "_ph" files are placeholders for builds that leave whole parts out.
    sources.retain(|p| {
        let name = p.file_name().unwrap().to_string_lossy();
        !name.ends_with("_ph.cpp")
    });
    sources.sort();

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .include(&libraw)
        // Not LIBRAW_NOTHREADS: that makes LibRaw's decoder state global, and Graft decodes on
        // several threads at once (thumbnails and the photo being opened).
        .define("LIBRAW_NODLL", None)
        // Deflate-compressed (floating-point) DNGs; zlib.h comes from shim/include.
        .define("USE_ZLIB", None)
        .include(root.join("shim/include"))
        .warnings(false)
        .extra_warnings(false)
        .opt_level(3)
        .files(&sources)
        .file(root.join("shim/graft_raw.cpp"));
    if build.get_compiler().is_like_msvc() {
        build
            .flag("/EHsc")
            .flag("/W0")
            .define("WIN32", None)
            .define("_CRT_SECURE_NO_WARNINGS", None);
    } else {
        build
            .flag_if_supported("-w")
            .flag_if_supported("-std=c++11");
    }
    build.compile("graft_libraw");

    println!("cargo:rerun-if-changed=shim/graft_raw.cpp");
    println!("cargo:rerun-if-changed=shim/include/zlib.h");
    println!("cargo:rerun-if-changed=libraw");
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "cpp") {
            out.push(path);
        }
    }
}
