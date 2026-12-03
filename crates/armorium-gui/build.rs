//! Compiles the Slint user interface.

fn main() {
    // The dark Fluent style matches the app's own dark theme for the few
    // standard widgets it uses (AboutSlint).
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI compiles");
}
