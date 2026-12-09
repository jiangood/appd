fn main() {
    // The Windows test harness links rfd, which imports TaskDialogIndirect:
    // that export exists only in Common Controls 6, which the loader picks
    // when the executable's manifest asks for it. tauri-build adds that
    // manifest to the app's binaries, not to test harnesses, so ask for it
    // here; without it `cargo test` fails at load with STATUS_ENTRYPOINT_NOT_FOUND.
    #[cfg(windows)]
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
         processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );

    tauri_build::build()
}
