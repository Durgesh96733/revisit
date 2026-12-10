//! Native file dialogs, run in Rust. The webview never sees or supplies a
//! file path: the user picks a file in the OS dialog, Rust reads it (with a
//! hard size cap) and passes only the bytes to the core for validation.

use revisit_core::{AppError, AppResult};
use std::io::Read;

/// Let the user pick one file; returns its bytes, or None if cancelled.
pub async fn pick_and_read(
    window: &tauri::WebviewWindow,
    title: &str,
    filter_name: &str,
    extensions: &[&str],
    max_bytes: usize,
) -> AppResult<Option<Vec<u8>>> {
    let Some(handle) = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(filter_name, extensions)
        .set_parent(window)
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = handle.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let f = std::fs::File::open(&path)?;
        let meta = f.metadata()?;
        if !meta.is_file() {
            return Err(AppError::validation("Please choose a file."));
        }
        if meta.len() > max_bytes as u64 {
            return Err(AppError::validation(format!(
                "That file is too large (limit {} KB).",
                max_bytes / 1024
            )));
        }
        let mut buf = Vec::with_capacity(meta.len() as usize);
        f.take(max_bytes as u64 + 1).read_to_end(&mut buf)?;
        if buf.len() > max_bytes {
            return Err(AppError::validation("That file is too large."));
        }
        Ok(Some(buf))
    })
    .await
    .map_err(|_| AppError::Internal("read task".into()))?
}

/// Ask where to save a text file and write it. Returns false if cancelled.
pub async fn save_text(
    window: &tauri::WebviewWindow,
    title: &str,
    default_name: &str,
    extension: &str,
    content: String,
) -> AppResult<bool> {
    save_bytes(window, title, default_name, extension, content.into_bytes()).await
}

/// Ask where to save a file (OS dialog only; the name is a suggestion the
/// user can change) and write the bytes. Returns false if cancelled.
pub async fn save_bytes(
    window: &tauri::WebviewWindow,
    title: &str,
    default_name: &str,
    extension: &str,
    content: Vec<u8>,
) -> AppResult<bool> {
    let Some(handle) = rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_file_name(default_name)
        .add_filter(extension.to_uppercase(), &[extension])
        .set_parent(window)
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let path = handle.path().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || std::fs::write(&path, &content))
        .await
        .map_err(|_| AppError::Internal("write task".into()))??;
    Ok(true)
}

/// CSV text must be UTF-8 (Excel: "CSV UTF-8" format).
pub fn utf8(bytes: Vec<u8>) -> AppResult<String> {
    String::from_utf8(bytes).map_err(|_| {
        AppError::validation(
            "The file isn't UTF-8 text. In Excel, use Save As → \"CSV UTF-8 (Comma delimited)\".",
        )
    })
}
