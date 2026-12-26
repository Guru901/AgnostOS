use crate::bootfs::{self, Error};
use alloc::string::String;

fn report(path: &str, error: Error) {
    let message = match error {
        Error::InvalidPath => "invalid path",
        Error::NotFound => "not found",
        Error::NotDirectory => "not a directory",
        Error::IsDirectory => "is a directory",
        Error::InvalidArchive => "invalid boot archive",
        Error::NotInitialized => "boot filesystem not initialized",
    };
    kprintln!("{path}: {message}");
}

pub(super) fn ls(args: &[&str]) {
    if args.len() > 1 {
        kprintln!("usage: ls [path]");
        return;
    }
    let path = args.first().copied().unwrap_or("/");
    match bootfs::filesystem().and_then(|fs| fs.list(path)) {
        Ok(entries) => {
            for (name, directory) in entries {
                if directory {
                    kprintln!("{name}/");
                } else {
                    kprintln!("{name}");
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
    match bootfs::filesystem().and_then(|fs| fs.read(path)) {
        Ok(data) => {
            let contents = String::from_utf8_lossy(data);
            kprint!("{contents}");
            if !contents.ends_with('\n') {
                kprintln!();
            }
        }
        Err(error) => report(path, error),
    }
}
