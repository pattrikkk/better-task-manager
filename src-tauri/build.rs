fn main() {
    // Release builds run as administrator (fan control, network limiter and
    // the FPS counter need it). TM_NO_ADMIN=1 skips that, e.g. for benchmarks.
    println!("cargo:rerun-if-env-changed=TM_NO_ADMIN");
    let mut windows = tauri_build::WindowsAttributes::new();
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    if release && std::env::var("TM_NO_ADMIN").is_err() {
        windows = windows.app_manifest(include_str!("manifest-admin.xml"));
    }
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("failed to run tauri-build");
}
