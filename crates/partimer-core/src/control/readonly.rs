//! A file system that can only be read: commands that only read data open the session on
//! it, so they can never write, rename or log anything, whatever the session would try.

use std::io;
use std::path::{Path, PathBuf};

use crate::storage::Fs;

pub struct ReadOnlyFs<F: Fs>(pub F);

fn refused() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "read-only")
}

impl<F: Fs> Fs for ReadOnlyFs<F> {
    fn read(&self, p: &Path) -> io::Result<Vec<u8>> {
        self.0.read(p)
    }

    fn write_sync(&self, _p: &Path, _b: &[u8]) -> io::Result<()> {
        Err(refused())
    }

    fn rename(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(refused())
    }

    fn copy(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(refused())
    }

    fn exists(&self, p: &Path) -> bool {
        self.0.exists(p)
    }

    fn try_exists(&self, p: &Path) -> io::Result<bool> {
        self.0.try_exists(p)
    }

    fn create_dir_all(&self, _p: &Path) -> io::Result<()> {
        Err(refused())
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        self.0.list(dir)
    }

    fn remove(&self, _p: &Path) -> io::Result<()> {
        Err(refused())
    }

    fn append(&self, _p: &Path, _b: &[u8]) -> io::Result<()> {
        Err(refused())
    }
}
