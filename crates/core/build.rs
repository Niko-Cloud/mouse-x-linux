//! Generates Rust bindings for the system libavif (the only C library that
//! sees skin bytes). Only the handful of decoder symbols we call are allowed
//! through, which keeps the generated file small and the unsafe surface clear.

fn main() {
    let lib = pkg_config::Config::new()
        .atleast_version("1.0")
        .probe("libavif")
        .expect(
            "libavif >= 1.0 not found (Arch: pacman -S libavif, Debian: apt install libavif-dev)",
        );

    let mut builder = bindgen::Builder::default()
        .header_contents("wrapper.h", "#include <avif/avif.h>\n")
        .allowlist_function("avifDecoderCreate")
        .allowlist_function("avifDecoderDestroy")
        .allowlist_function("avifDecoderSetIOMemory")
        .allowlist_function("avifDecoderParse")
        .allowlist_function("avifDecoderNextImage")
        .allowlist_function("avifRGBImageSetDefaults")
        .allowlist_function("avifRGBImageAllocatePixels")
        .allowlist_function("avifRGBImageFreePixels")
        .allowlist_function("avifImageYUVToRGB")
        .allowlist_function("avifResultToString")
        .allowlist_var("AVIF_RESULT_OK")
        .layout_tests(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));
    for path in &lib.include_paths {
        builder = builder.clang_arg(format!("-I{}", path.display()));
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    builder
        .generate()
        .expect("bindgen failed on avif.h")
        .write_to_file(out.join("avif_sys.rs"))
        .expect("write bindings");
}
