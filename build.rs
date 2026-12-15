fn main() {
    // Light Fluent widgets whatever the desktop theme is; the app forces its own colours too.
    let cfg = slint_build::CompilerConfiguration::new().with_style("fluent-light".into());
    slint_build::compile_with_config("ui/app.slint", cfg).expect("compile ui/app.slint");
}
