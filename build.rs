//! Package bootfs/ as a deterministic, uncompressed ustar archive.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const BLOCK: usize = 512;

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=bootfs");
    let root = Path::new("bootfs");
    let mut archive = Vec::new();
    append_directory(root, root, &mut archive)?;
    archive.resize(archive.len() + 2 * BLOCK, 0);
    let output =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing OUT_DIR"))?);
    fs::write(output.join("bootfs.tar"), archive)
}

fn append_directory(root: &Path, directory: &Path, archive: &mut Vec<u8>) -> io::Result<()> {
    let mut children = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let path = child.path();
        let kind = child.file_type()?;
        if !kind.is_dir() && !kind.is_file() {
            return Err(io::Error::other(format!(
                "unsupported bootfs entry: {}",
                path.display()
            )));
        }
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        let name = relative
            .iter()
            .map(|part| {
                part.to_str()
                    .ok_or_else(|| io::Error::other("non-UTF-8 bootfs path"))
            })
            .collect::<io::Result<Vec<_>>>()?
            .join("/");
        let name = if kind.is_dir() {
            format!("{name}/")
        } else {
            name
        };
        if name.len() > 100 {
            return Err(io::Error::other(format!(
                "bootfs path exceeds 100 bytes: {name}"
            )));
        }
        let data = if kind.is_file() {
            fs::read(&path)?
        } else {
            Vec::new()
        };
        let mut header = [0u8; BLOCK];
        header[..name.len()].copy_from_slice(name.as_bytes());
        octal(
            &mut header[100..108],
            if kind.is_dir() { 0o755 } else { 0o644 },
        )?;
        octal(&mut header[108..116], 0)?;
        octal(&mut header[116..124], 0)?;
        octal(&mut header[124..136], data.len() as u64)?;
        octal(&mut header[136..148], 0)?;
        header[148..156].fill(b' ');
        header[156] = if kind.is_dir() { b'5' } else { b'0' };
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u64 = header.iter().map(|&byte| u64::from(byte)).sum();
        let checksum_text = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(checksum_text.as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(&data);
        let padding = (BLOCK - data.len() % BLOCK) % BLOCK;
        archive.resize(archive.len() + padding, 0);
        if kind.is_dir() {
            append_directory(root, &path, archive)?;
        }
    }
    Ok(())
}

fn octal(field: &mut [u8], value: u64) -> io::Result<()> {
    let text = format!("{value:0width$o}\0", width = field.len() - 1);
    if text.len() != field.len() {
        return Err(io::Error::other("tar field overflow"));
    }
    field.copy_from_slice(text.as_bytes());
    Ok(())
}
