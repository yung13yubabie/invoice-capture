#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::{Command, ExitCode};

use sha2::{Digest, Sha256};

const MAGIC: &[u8; 16] = b"InvoiceBundleV01";
const TRAILER_SIZE: u64 = 24;
const FILES: &str = include_str!("../scripts/windows-bundle-files.txt");
const MAX_BUNDLE_BYTES: u64 = 400 * 1024 * 1024;

fn invalid_bundle() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "離線發行檔不完整或已損毀")
}

fn unpack(source: &mut (impl Read + Seek), directory: &Path) -> io::Result<()> {
    let end = source.seek(SeekFrom::End(0))?;
    let footer = end.checked_sub(TRAILER_SIZE).ok_or_else(invalid_bundle)?;
    source.seek(SeekFrom::Start(footer))?;
    let mut offset = [0; 8];
    let mut marker = [0; 16];
    source.read_exact(&mut offset)?;
    source.read_exact(&mut marker)?;
    let start = u64::from_le_bytes(offset);
    let mut remaining = footer.checked_sub(start).ok_or_else(invalid_bundle)?;
    if &marker != MAGIC || start == 0 || remaining > MAX_BUNDLE_BYTES {
        return Err(invalid_bundle());
    }
    source.seek(SeekFrom::Start(start))?;

    // Paths come from the compiled-in list. The appended data contains no paths.
    let mut buffer = vec![0_u8; 64 * 1024];
    for name in FILES.lines() {
        remaining = remaining.checked_sub(40).ok_or_else(invalid_bundle)?;
        let mut length = [0; 8];
        let mut expected = [0; 32];
        source.read_exact(&mut length)?;
        source.read_exact(&mut expected)?;
        let length = u64::from_le_bytes(length);
        if length == 0 {
            return Err(invalid_bundle());
        }
        remaining = remaining.checked_sub(length).ok_or_else(invalid_bundle)?;
        let path = directory.join(name);
        fs::create_dir_all(path.parent().expect("bundled file has a parent"))?;
        let mut output = File::create_new(&path)?;
        let mut data = source.by_ref().take(length);
        let mut digest = Sha256::new();
        loop {
            let read = data.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
            output.write_all(&buffer[..read])?;
        }
        if data.limit() != 0 || digest.finalize()[..] != expected {
            return Err(invalid_bundle());
        }
    }
    if remaining != 0 {
        return Err(invalid_bundle());
    }
    Ok(())
}

fn launch() -> io::Result<ExitCode> {
    let source = std::env::current_exe()?;
    let mut input = BufReader::new(File::open(&source)?);
    let mut directory = tempfile::Builder::new();
    directory.prefix("InvoiceCapture-");
    let directory = if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|path| Path::new(path).is_absolute())
            .ok_or_else(|| io::Error::other("無法取得本機 AppData 資料夾"))?;
        directory.tempdir_in(local)?
    } else {
        directory.tempdir()?
    };
    unpack(&mut input, directory.path())?;
    let status = Command::new(directory.path().join("InvoiceCapture.exe"))
        .args(std::env::args_os().skip(1))
        .status()?;
    directory.close()?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(windows)]
fn show_error(message: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(window: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
    }
    let text: Vec<_> = message.encode_utf16().chain([0]).collect();
    let caption: Vec<_> = "InvoiceCapture".encode_utf16().chain([0]).collect();
    // The text and caption are live, null-terminated UTF-16 buffers.
    unsafe { MessageBoxW(0, text.as_ptr(), caption.as_ptr(), 0x10) };
}

fn main() -> ExitCode {
    match launch() {
        Ok(status) => status,
        Err(error) => {
            let message = format!("InvoiceCapture 無法完成作業。{error}");
            eprintln!("{message}");
            #[cfg(windows)]
            if std::env::args_os().nth(1).as_deref()
                != Some(std::ffi::OsStr::new("--verify-offline"))
            {
                show_error(&message);
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn test_payload() -> Vec<u8> {
        let mut data = b"EXE".to_vec();
        for name in FILES.lines() {
            data.extend_from_slice(&(name.len() as u64).to_le_bytes());
            data.extend_from_slice(&Sha256::digest(name.as_bytes()));
            data.extend_from_slice(name.as_bytes());
        }
        data.extend_from_slice(&3_u64.to_le_bytes());
        data.extend_from_slice(MAGIC);
        data
    }

    #[test]
    fn exact_layout_extracts_to_new_files() {
        let dir = tempfile::tempdir().unwrap();
        unpack(&mut Cursor::new(test_payload()), dir.path()).unwrap();
        for name in FILES.lines() {
            assert_eq!(fs::read(dir.path().join(name)).unwrap(), name.as_bytes());
        }
        assert!(unpack(&mut Cursor::new(test_payload()), dir.path()).is_err());
    }

    #[test]
    fn malformed_footer_or_length_is_rejected() {
        let mut payload = test_payload();
        let dir = tempfile::tempdir().unwrap();
        assert!(unpack(&mut Cursor::new(&payload[..payload.len() - 1]), dir.path()).is_err());
        payload[3..11].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(unpack(&mut Cursor::new(payload), dir.path()).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn altered_file_is_rejected_even_at_the_original_length() {
        let mut payload = test_payload();
        payload[3 + 40] ^= 0x01;
        let dir = tempfile::tempdir().unwrap();
        assert!(unpack(&mut Cursor::new(payload), dir.path()).is_err());
        assert!(!dir.path().join("ffmpeg.exe").exists());
    }
}
