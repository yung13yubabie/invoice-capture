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
            std::process::ExitCode::FAILURE
        }
    }
}
