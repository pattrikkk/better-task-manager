fn main() {
    // The interface: compiled from ui/*.slint into Rust at build time.
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new()
            .with_style("fluent".into())
            // translations/<lang>/LC_MESSAGES/task-manager.po, without per-component contexts.
            .with_bundled_translations("translations")
            .with_default_translation_context(slint_build::DefaultTranslationContext::None),
    )
    .expect("failed to compile the interface");

    // App icon and manifest. Release builds run as administrator (fan control,
    // network limiter and FPS counter need it); TM_NO_ADMIN=1 skips that.
    println!("cargo:rerun-if-changed=translations");
    println!("cargo:rerun-if-env-changed=TM_NO_ADMIN");
    println!("cargo:rerun-if-changed=manifest-admin.xml");
    println!("cargo:rerun-if-changed=manifest.xml");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let admin = release && std::env::var("TM_NO_ADMIN").is_err();
    let rc = if admin { "app-admin.rc" } else { "app.rc" };
    println!("cargo:rerun-if-changed={rc}");
    embed_resource::compile(rc, embed_resource::NONE).manifest_required().expect("failed to embed resources");
}
