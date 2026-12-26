//! Read-only in-memory filesystem unpacked from the build-generated boot archive.

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use spin::Once;

const BLOCK: usize = 512;
const ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bootfs.tar"));
static FILESYSTEM: Once<BootFs> = Once::new();

#[derive(Debug, Eq, PartialEq)]
pub enum Entry {
    Directory,
    File(Vec<u8>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidPath,
    NotFound,
    NotDirectory,
    IsDirectory,
    InvalidArchive,
    NotInitialized,
}

pub struct BootFs {
    entries: BTreeMap<String, Entry>,
}

/// Unpack the embedded archive once the kernel heap is available.
pub fn initialize() -> Result<(), Error> {
    let filesystem = BootFs::unpack(ARCHIVE)?;
    FILESYSTEM.call_once(|| filesystem);
    Ok(())
}

pub fn filesystem() -> Result<&'static BootFs, Error> {
    FILESYSTEM.get().ok_or(Error::NotInitialized)
}

impl BootFs {
    /// Unpack regular files and directories from an uncompressed ustar archive.
    pub fn unpack(archive: &[u8]) -> Result<Self, Error> {
        let mut entries = BTreeMap::new();
        entries.insert("/".to_string(), Entry::Directory);
        let mut offset = 0usize;
        loop {
            let end = offset.checked_add(BLOCK).ok_or(Error::InvalidArchive)?;
            let header = archive.get(offset..end).ok_or(Error::InvalidArchive)?;
            if header.iter().all(|&byte| byte == 0) {
                let second = archive
                    .get(end..end.checked_add(BLOCK).ok_or(Error::InvalidArchive)?)
                    .ok_or(Error::InvalidArchive)?;
                if !second.iter().all(|&byte| byte == 0) {
                    return Err(Error::InvalidArchive);
                }
                return Ok(Self { entries });
            }
            if &header[257..263] != b"ustar\0" || header[345..500].iter().any(|&byte| byte != 0) {
                return Err(Error::InvalidArchive);
            }
            let checksum = parse_octal(&header[148..156])?;
            let actual: u64 = header
                .iter()
                .enumerate()
                .map(|(i, &byte)| u64::from(if (148..156).contains(&i) { b' ' } else { byte }))
                .sum();
            if checksum != actual {
                return Err(Error::InvalidArchive);
            }
            let name_end = header[..100]
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(100);
            let name =
                core::str::from_utf8(&header[..name_end]).map_err(|_| Error::InvalidArchive)?;
            let name = name.trim_end_matches('/');
            if name.is_empty()
                || name.starts_with('/')
                || name
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
            {
                return Err(Error::InvalidArchive);
            }
            let path = normalize(name).map_err(|_| Error::InvalidArchive)?;
            let size = usize::try_from(parse_octal(&header[124..136])?)
                .map_err(|_| Error::InvalidArchive)?;
            let data_end = end.checked_add(size).ok_or(Error::InvalidArchive)?;
            let data = archive.get(end..data_end).ok_or(Error::InvalidArchive)?;
            let entry = match header[156] {
                b'5' if size == 0 => Entry::Directory,
                b'0' | 0 => Entry::File(data.to_vec()),
                _ => return Err(Error::InvalidArchive),
            };
            let parent = path
                .rsplit_once('/')
                .map(|(parent, _)| if parent.is_empty() { "/" } else { parent })
                .ok_or(Error::InvalidArchive)?;
            if !matches!(entries.get(parent), Some(Entry::Directory)) || entries.contains_key(&path)
            {
                return Err(Error::InvalidArchive);
            }
            entries.insert(path, entry);
            let padding = (BLOCK - size % BLOCK) % BLOCK;
            offset = data_end.checked_add(padding).ok_or(Error::InvalidArchive)?;
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<(&str, bool)>, Error> {
        let path = normalize(path)?;
        match self.entries.get(&path) {
            None => return Err(Error::NotFound),
            Some(Entry::File(_)) => return Err(Error::NotDirectory),
            Some(Entry::Directory) => {}
        }
        let mut children = Vec::new();
        for (name, entry) in &self.entries {
            if name == "/" {
                continue;
            }
            let Some((parent, leaf)) = name.rsplit_once('/') else {
                continue;
            };
            let parent = if parent.is_empty() { "/" } else { parent };
            if parent == path {
                children.push((leaf, matches!(entry, Entry::Directory)));
            }
        }
        Ok(children)
    }

    pub fn read(&self, path: &str) -> Result<&[u8], Error> {
        let path = normalize(path)?;
        match self.entries.get(&path) {
            Some(Entry::File(data)) => Ok(data),
            Some(Entry::Directory) => Err(Error::IsDirectory),
            None => Err(Error::NotFound),
        }
    }
}

fn parse_octal(bytes: &[u8]) -> Result<u64, Error> {
    let mut value = 0u64;
    let mut digits = false;
    for &byte in bytes {
        match byte {
            b'0'..=b'7' => {
                value = value
                    .checked_mul(8)
                    .and_then(|n| n.checked_add(u64::from(byte - b'0')))
                    .ok_or(Error::InvalidArchive)?;
                digits = true;
            }
            0 | b' ' if !digits => {}
            0 | b' ' => break,
            _ => return Err(Error::InvalidArchive),
        }
    }
    if digits {
        Ok(value)
    } else {
        Err(Error::InvalidArchive)
    }
}

fn normalize(path: &str) -> Result<String, Error> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(Error::InvalidPath);
                }
            }
            _ if part.contains('\0') => return Err(Error::InvalidPath),
            _ => parts.push(part),
        }
    }
    let mut result = String::from("/");
    result.push_str(&parts.join("/"));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_generated_archive() {
        let fs = BootFs::unpack(ARCHIVE).unwrap();
        assert!(
            fs.list("/")
                .unwrap()
                .iter()
                .any(|(name, dir)| *name == "docs" && *dir)
        );
        assert_eq!(fs.read("./docs//about.txt"), fs.read("/docs/about.txt"));
        assert!(
            core::str::from_utf8(fs.read("welcome.txt").unwrap())
                .unwrap()
                .contains("AgnostOS")
        );
        assert_eq!(fs.read("../welcome.txt"), Err(Error::InvalidPath));
        assert_eq!(fs.read("/docs"), Err(Error::IsDirectory));
        assert_eq!(fs.list("/welcome.txt"), Err(Error::NotDirectory));
        assert_eq!(fs.read("/missing"), Err(Error::NotFound));
    }

    #[test]
    fn rejects_corrupted_and_truncated_archives() {
        assert!(matches!(
            BootFs::unpack(&ARCHIVE[..20]),
            Err(Error::InvalidArchive)
        ));
        let mut corrupted = ARCHIVE.to_vec();
        corrupted[0] ^= 1;
        assert!(matches!(
            BootFs::unpack(&corrupted),
            Err(Error::InvalidArchive)
        ));
        assert!(matches!(
            BootFs::unpack(&ARCHIVE[..ARCHIVE.len() - BLOCK]),
            Err(Error::InvalidArchive)
        ));
    }
}
