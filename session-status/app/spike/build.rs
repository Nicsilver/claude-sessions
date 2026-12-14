fn main() {
    slint_build::compile("ui/spike.slint").expect("compiling ui/spike.slint");

    // The prebuilt Skia wants STL helpers newer than the installed MSVC toolset ships; the linker
    // only falls back to these when the real symbol is missing.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for name in [
            "min_element_f",
            "max_element_f",
            "minmax_element_f",
            "search_1",
            "find_last_trivial_1",
            "find_first_of_trivial_pos_1",
        ] {
            println!("cargo:rustc-link-arg-bins=/ALTERNATENAME:__std_{name}=battlog_fallback_std_{name}");
        }
    }
}
