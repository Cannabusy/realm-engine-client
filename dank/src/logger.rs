//! Asynchronous non-blocking file logger writing to `%APPDATA%/DankRealm/dankrealm.log`.
//!
//! Uses an unbounded MPSC channel drained by a dedicated background thread so
//! proxy, IPC, and UI threads never block on disk I/O.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static LOG_TX: OnceLock<Sender<String>> = OnceLock::new();

fn log_file_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let dir = PathBuf::from(appdata).join("DankRealm");
    let _ = fs::create_dir_all(&dir);
    Some(dir.join("dankrealm.log"))
}

/// Initialize the background log writer thread (truncates previous log on startup).
pub fn init() {
    let (tx, rx) = mpsc::channel::<String>();
    if LOG_TX.set(tx).is_err() {
        return;
    }

    std::thread::spawn(move || {
        let Some(path) = log_file_path() else { return };
        let Ok(file) = File::create(&path) else { return };
        let mut writer = BufWriter::new(file);
        let _ = writeln!(writer, "=== DankRealm diagnostic log started ===");
        let _ = writer.flush();

        while let Ok(line) = rx.recv() {
            let _ = writeln!(writer, "{line}");
            // Drain any additional queued lines before flushing.
            while let Ok(more) = rx.try_recv() {
                let _ = writeln!(writer, "{more}");
            }
            let _ = writer.flush();
        }
    });
}

/// Queue a line for asynchronous write to `dankrealm.log`.
pub fn write_line(msg: String) {
    if let Some(tx) = LOG_TX.get() {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let secs = ms / 1000;
        let frac = ms % 1000;
        let _ = tx.send(format!("[{secs}.{frac:03}] {msg}"));
    }
}

#[macro_export]
macro_rules! dlog {
    ($($arg:tt)*) => {
        $crate::logger::write_line(format!($($arg)*))
    };
}
