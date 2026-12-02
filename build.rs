fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/invoice-capture.ico");
        for (feature, binary) in [
            ("CARGO_FEATURE_DESKTOP", "InvoiceCapture"),
            ("CARGO_FEATURE_WINDOWS_BUNDLE", "InvoiceCaptureOffline"),
        ] {
            if std::env::var_os(feature).is_some() {
                winresource::WindowsResource::new()
                    .set_icon("assets/invoice-capture.ico")
                    .compile_for(binary)
                    .expect("could not embed the Windows icon");
            }
        }
    }
}
