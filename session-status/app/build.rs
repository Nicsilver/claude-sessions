fn main() {
    slint_build::compile("ui/app.slint").expect("compiling ui/app.slint");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        // The native message box (TaskDialog, for the custom button labels) only exists in
        // comctl32 v6, which an exe gets only by asking for it in its manifest.
        res.set_manifest(MANIFEST);
        res.compile().expect("embedding the exe icon");
    }

    // Skia's static libs import opengl32.dll, which this CPU-only build never uses. Loading it at
    // process start cost ~50 ms, which every `record` hook invocation paid, so it loads on first use.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
    }

    // The prebuilt Skia wants STL helpers newer than the installed MSVC toolset ships; the linker
    // only falls back to src/stl_shims.rs when the real symbol is missing.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for name in [
            "min_element_f",
            "max_element_f",
            "minmax_element_f",
            "search_1",
            "find_last_trivial_1",
            "find_first_of_trivial_pos_1",
        ] {
            println!(
                "cargo:rustc-link-arg-bins=/ALTERNATENAME:__std_{name}=claude_sessions_fallback_std_{name}"
            );
        }
    }
}

const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>"#;
