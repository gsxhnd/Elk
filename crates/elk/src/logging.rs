//! Logging: rolling file at `logs/elk.log`, 5 MB x 3 (docs/plan/02).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use tracing_subscriber::EnvFilter;

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const KEEP: u32 = 3;

pub fn init(logs_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(logs_dir)?;
    let writer = RollingFile::open(logs_dir.join("elk.log"))?;
    let shared = Arc::new(Mutex::new(writer));
    let filter = EnvFilter::try_from_env("ELK_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(move || SharedWriter(shared.clone()))
        .with_ansi(false)
        .init();
    Ok(())
}

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<RollingFile>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

struct RollingFile {
    path: PathBuf,
    file: File,
    written: u64,
}

impl RollingFile {
    fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(RollingFile {
            path,
            file,
            written,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        // Close the active handle before renaming so the old log is kept intact.
        let placeholder_path = self.path.with_extension("log.rotating");
        let placeholder = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&placeholder_path)?;
        drop(std::mem::replace(&mut self.file, placeholder));
        // elk.log -> elk.log.1 -> ... -> elk.log.KEEP (oldest dropped)
        for i in (1..KEEP).rev() {
            let from = with_suffix(&self.path, i);
            let to = with_suffix(&self.path, i + 1);
            if from.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
        std::fs::rename(&self.path, with_suffix(&self.path, 1))?;
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let _ = std::fs::remove_file(placeholder_path);
        self.written = 0;
        Ok(())
    }
}

impl Write for RollingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written + buf.len() as u64 > MAX_BYTES && self.written > 0 {
            self.rotate()?;
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn with_suffix(path: &Path, n: u32) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{n}"));
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_when_full() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.log");
        let mut writer = RollingFile::open(path.clone()).unwrap();
        for _ in 0..3 {
            writer.write_all(&vec![b'x'; 2048]).unwrap();
            writer.flush().unwrap();
        }
        // Not yet rotated at this size; force rotation with a big write.
        writer
            .write_all(&vec![b'y'; MAX_BYTES as usize + 1])
            .unwrap();
        writer.flush().unwrap();
        let backup = with_suffix(&path, 1);
        assert!(backup.exists(), "old log rotated to .1");
        let kept = std::fs::read(&backup).unwrap();
        assert!(
            kept.windows(3).any(|window| window == b"xxx"),
            "rotation must keep the previous log contents, got {} bytes",
            kept.len()
        );
        assert!(
            kept.windows(3).any(|window| window == b"yyy")
                || std::fs::read(&path)
                    .unwrap()
                    .windows(3)
                    .any(|window| window == b"yyy"),
            "the write that triggered rotation must still be stored"
        );
    }
}
