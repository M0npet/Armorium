//! Compiles the Slint user interface.

fn main() {
    // The dark Fluent style matches the app's own dark theme for the few
    // standard widgets it uses (AboutSlint).
    // Translations are compiled into the app (lang/<code>/LC_MESSAGES/
    // armorium-gui.po). Messages have no context: the English text is the key.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI compiles");
}
