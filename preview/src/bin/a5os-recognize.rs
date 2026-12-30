//! Print the text on one page of the PDF or image on standard input, for the
//! action broker. It receives an open file, never a path, and has the same
//! limits on size, memory and time as Preview.
#[path = "../document.rs"]
#[allow(dead_code, reason = "Preview uses the rest")]
mod document;

use std::{path::Path, process::ExitCode};

fn main() -> ExitCode {
    let page = std::env::args().nth(1).and_then(|page| page.parse().ok());
    let Some(page) = page.filter(|page| *page > 0) else {
        eprintln!("Usage: recognize PAGE < FILE");
        return ExitCode::from(2);
    };
    // The decoders inherit standard input, so this names the same open file.
    match read(Path::new("/proc/self/fd/0"), page) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn read(path: &Path, page: u32) -> Result<String, String> {
    let (frame, pages) = document::load(path, page, None)?;
    if page > pages.unwrap_or(1) {
        return Err("There is no such page.".into());
    }
    frame.image.text()
}
