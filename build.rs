fn main() {
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        println!("cargo:rerun-if-changed=assets/invoice-capture.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/invoice-capture.ico")
            .compile_for("InvoiceCapture")
            .expect("could not embed InvoiceCapture.exe icon");
    }
}
