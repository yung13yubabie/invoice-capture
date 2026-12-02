#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod release_probe;

fn main() -> std::process::ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().as_deref() == Some(std::ffi::OsStr::new("--verify-offline")) {
        return release_probe::run(arguments);
    }

    match invoice_capture::desktop::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            #[cfg(windows)]
            rfd::MessageDialog::new()
                .set_title("InvoiceCapture")
                .set_level(rfd::MessageLevel::Error)
                .set_description(
                    "無法開啟發票整理視窗。請確認顯示驅動程式或以本機桌面工作階段重試。",
                )
                .show();
            std::process::ExitCode::FAILURE
        }
    }
}
