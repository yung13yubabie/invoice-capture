use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use invoice_capture::video::analyze_video;

fn main() -> ExitCode {
    let Some(path) = env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("用法：cargo run --example inspect_video -- <本機 MP4 或 MOV>");
        return ExitCode::FAILURE;
    };
    let result = analyze_video(&path, &AtomicBool::new(false), |_| {});
    let analysis = match result {
        Ok(analysis) => analysis,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    for page in analysis.candidates {
        println!(
            "候選 {}：{}–{} ms，選幀 {} ms，評分 {:.2}，疑似重複 {:?}",
            page.id,
            page.start_ms,
            page.end_ms,
            page.best.timestamp_ms,
            page.best.score,
            page.suspected_duplicate_of
        );
    }
    ExitCode::SUCCESS
}
