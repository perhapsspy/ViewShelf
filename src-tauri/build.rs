use std::io::Write;
use std::path::PathBuf;

fn main() {
    // Embed the vendored 7-Zip binaries deflate-compressed: raw they
    // add ~2.5MB to the exe, compressed ~1.1MB. flate2 is already a
    // runtime dependency (ZIP entries), so decompression at unpack
    // time costs no new crate. Only the Windows build embeds them;
    // other targets never read the generated files, so a checkout
    // without vendor/ still builds/tests on Linux.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
        for name in ["7z.exe", "7z.dll"] {
            let src = PathBuf::from(format!("../vendor/{name}"));
            println!("cargo:rerun-if-changed={}", src.display());
            let raw = std::fs::read(&src).unwrap_or_else(|e| {
                panic!(
                    "embedded 7-Zip input {} unreadable ({e}); \
                     run scripts/fetch_vendor.py first",
                    src.display()
                )
            });
            let mut encoder = flate2::write::DeflateEncoder::new(
                Vec::new(),
                flate2::Compression::best(),
            );
            encoder.write_all(&raw).expect("deflate 7-Zip");
            let compressed = encoder.finish().expect("deflate 7-Zip");
            std::fs::write(out.join(format!("{name}.deflate")), compressed)
                .expect("write compressed 7-Zip");
        }
    }
    tauri_build::build()
}
