//! Writes the exact received bytes to a .bin file and a timestamped readable copy to a .log file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::line_assembler::LineAssembler;
use crate::model::{EventKind, Line, LineKind, LinkEvent, Time, ViewMode};

/// Closed when dropped; `close` also says whether everything reached the files.
pub struct CaptureLog {
    raw: BufWriter<File>,
    text: BufWriter<File>,
    assembler: LineAssembler,
    /// Lines the assembler has finished and that are not written yet.
    finished: Vec<Line>,
    base_path: PathBuf,
}

impl CaptureLog {
    pub fn new(dir: &Path, now: Time) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let dir = std::path::absolute(dir)?;
        let stem = now.format("capture-%Y%m%d-%H%M%S").to_string();
        let mut base_path = dir.join(&stem);
        let mut n = 2;
        while base_path.with_extension("bin").exists() || base_path.with_extension("log").exists() {
            base_path = dir.join(format!("{stem}-{n}"));
            n += 1;
        }
        let create = |extension| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(base_path.with_extension(extension))
                .map(BufWriter::new)
        };
        Ok(Self {
            raw: create("bin")?,
            text: create("log")?,
            assembler: LineAssembler::new(ViewMode::Auto),
            finished: Vec::new(),
            base_path,
        })
    }

    /// The path of both files, without the extension.
    pub fn base_path(&self) -> &Path {
        &self.base_path
    }

    pub fn write(&mut self, e: &LinkEvent) -> io::Result<()> {
        if e.kind == EventKind::Rx {
            self.raw.write_all(&e.data)?;
        }
        self.assembler.feed(e, &mut self.finished);
        self.write_finished()
    }

    pub fn tick(&mut self, now: Time) -> io::Result<()> {
        self.assembler.tick(now, &mut self.finished);
        self.write_finished()
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.raw.flush()?;
        self.text.flush()
    }

    pub fn close(mut self) -> io::Result<()> {
        self.complete()
    }

    fn complete(&mut self) -> io::Result<()> {
        self.assembler.finish(&mut self.finished);
        let text = self.write_finished();
        // The raw bytes are flushed even if the readable copy failed.
        self.raw.flush().and(text).and(self.text.flush())
    }

    fn write_finished(&mut self) -> io::Result<()> {
        for line in self.finished.drain(..) {
            let kind = match line.kind {
                LineKind::Sent => "SENT",
                LineKind::Info => "--  ",
                LineKind::Text | LineKind::Hex => "RX  ",
            };
            writeln!(
                self.text,
                "{} {kind} {}",
                line.time.format("%Y-%m-%d %H:%M:%S%.3f"),
                line.content()
            )?;
        }
        Ok(())
    }

    /// Makes every later write to the files fail, as a full or removed disk would.
    #[cfg(test)]
    pub(crate) fn fail_writes(&mut self) {
        for (file, extension) in [(&mut self.raw, "bin"), (&mut self.text, "log")] {
            // A file opened for reading only.
            *file = BufWriter::new(File::open(self.base_path.with_extension(extension)).unwrap());
        }
    }
}

impl Drop for CaptureLog {
    fn drop(&mut self) {
        // After `close` there is nothing left to write, and a failure was reported there.
        let _ = self.complete();
    }
}
