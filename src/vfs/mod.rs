//! Common read-only filesystem interface and root filesystem registration.

use alloc::{string::String, vec::Vec};
use spin::Once;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidPath,
    NotFound,
    NotDirectory,
    IsDirectory,
    Io,
    NotMounted,
    AlreadyMounted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileType {
    File,
    Directory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metadata {
    pub file_type: FileType,
    /// File length in bytes. Directories report zero.
    pub size: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirEntry {
    pub name: String,
    pub file_type: FileType,
}

/// Read-only operations shared by in-memory and future storage-backed filesystems.
/// Paths are rooted at the filesystem's / directory. Returned data is owned so
/// implementations can read from devices without exposing their internal buffers.
pub trait FileSystem: Send + Sync {
    fn read(&self, path: &str) -> Result<Vec<u8>, Error>;
    fn list(&self, path: &str) -> Result<Vec<DirEntry>, Error>;
    fn metadata(&self, path: &str) -> Result<Metadata, Error>;
}

static ROOT: Once<&'static dyn FileSystem> = Once::new();

/// Register the root filesystem once during boot.
pub fn mount_root(filesystem: &'static dyn FileSystem) -> Result<(), Error> {
    let mut mounted = false;
    ROOT.call_once(|| {
        mounted = true;
        filesystem
    });
    if mounted {
        Ok(())
    } else {
        Err(Error::AlreadyMounted)
    }
}

/// Return the filesystem mounted at /.
pub fn root() -> Result<&'static dyn FileSystem, Error> {
    ROOT.get().copied().ok_or(Error::NotMounted)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EmptyFs;

    impl FileSystem for EmptyFs {
        fn read(&self, _: &str) -> Result<Vec<u8>, Error> {
            Err(Error::NotFound)
        }

        fn list(&self, _: &str) -> Result<Vec<DirEntry>, Error> {
            Ok(Vec::new())
        }

        fn metadata(&self, _: &str) -> Result<Metadata, Error> {
            Ok(Metadata {
                file_type: FileType::Directory,
                size: 0,
            })
        }
    }

    static EMPTY: EmptyFs = EmptyFs;

    #[test]
    fn mounts_and_dispatches_through_the_interface() {
        assert!(matches!(root(), Err(Error::NotMounted)));
        assert_eq!(mount_root(&EMPTY), Ok(()));
        let fs = root().unwrap();
        assert_eq!(fs.metadata("/").unwrap().file_type, FileType::Directory);
        assert!(fs.list("/").unwrap().is_empty());
        assert_eq!(fs.read("/missing"), Err(Error::NotFound));
        assert_eq!(mount_root(&EMPTY), Err(Error::AlreadyMounted));
    }
}
