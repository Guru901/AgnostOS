use crate::vfs::{self, Error, FileType};
use alloc::string::String;

fn report(path: &str, error: Error) {
    let message = match error {
        Error::InvalidPath => "invalid path",
        Error::NotFound => "not found",
        Error::NotDirectory => "not a directory",
        Error::IsDirectory => "is a directory",
        Error::Io => "I/O error",
        Error::NotMounted => "no root filesystem mounted",
        Error::AlreadyMounted => "root filesystem already mounted",
    };
    kprintln!("{path}: {message}");
}

pub(super) fn ls(args: &[&str]) {
    if args.len() > 1 {
        kprintln!("usage: ls [path]");
        return;
    }
    let path = args.first().copied().unwrap_or("/");
    match vfs::root().and_then(|fs| fs.list(path)) {
        Ok(entries) => {
            for entry in entries {
                if entry.file_type == FileType::Directory {
                    kprintln!("{}/", entry.name);
                } else {
                    kprintln!("{}", entry.name);
                }
            }
        }
        Err(error) => report(path, error),
    }
}

pub(super) fn cat(args: &[&str]) {
    let [path] = args else {
        kprintln!("usage: cat <path>");
        return;
    };
    match vfs::root().and_then(|fs| fs.read(path)) {
        Ok(data) => {
            let contents = String::from_utf8_lossy(&data);
            kprint!("{contents}");
            if !contents.ends_with('\n') {
                kprintln!();
            }
        }
        Err(error) => report(path, error),
    }
}

pub(super) fn stat(args: &[&str]) {
    let [path] = args else {
        kprintln!("usage: stat <path>");
        return;
    };
    match vfs::root().and_then(|fs| fs.metadata(path)) {
        Ok(metadata) => {
            let kind = match metadata.file_type {
                FileType::File => "file",
                FileType::Directory => "directory",
            };
            kprintln!("type: {kind}");
            kprintln!("size: {} bytes", metadata.size);
        }
        Err(error) => report(path, error),
    }
}
