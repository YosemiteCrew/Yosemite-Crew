//! Single writer, pinned to a private per-account directory. Never resolve a
//! renderer-supplied path. Directory-relative operations survive parent renames.
use super::{FileKind, Storage};
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, flock, openat, renameat, unlinkat};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

pub struct Profile {
    dir: File,
    uid: u32,
}

fn invalid() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

impl Profile {
    /// The caller must provision an exclusive absolute profile for this
    /// principal. Legacy sessions contain no independent proof of identity.
    pub fn bind(root: &Path) -> io::Result<Self> {
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY;
        let mut dir = File::open("/")?;
        if !root.is_absolute() {
            return Err(invalid());
        }
        for part in root.components().skip(1) {
            let Component::Normal(name) = part else {
                return Err(invalid());
            };
            dir = openat(&dir, name, flags, Mode::empty())?.into();
        }
        let meta = dir.metadata()?;
        if meta.mode() & 0o077 != 0 {
            return Err(invalid());
        }
        flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self {
            dir,
            uid: meta.uid(),
        })
    }

    fn existing(&self, name: &str) -> io::Result<Option<File>> {
        let file = match openat(
            &self.dir,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        ) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let m = file.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.uid() != self.uid {
            return Err(invalid());
        }
        Ok(Some(file))
    }
}

impl Storage for Profile {
    fn read(&self, kind: FileKind) -> io::Result<Option<Vec<u8>>> {
        self.existing(kind.name())?
            .map(|mut f| {
                let mut data = Vec::new();
                f.read_to_end(&mut data).map(|_| data)
            })
            .transpose()
    }

    fn replace(&self, kind: FileKind, bytes: Option<&[u8]>) -> io::Result<()> {
        let name = kind.name();
        let present = self.existing(name)?.is_some();
        let draft = format!(".{name}.new");
        // A crash before rename leaves only this reserved, uncommitted file.
        // Purging a profile must retire that copy even if the primary is absent.
        if self.existing(&draft)?.is_some() {
            self.remove(&draft)?;
        }
        let result = match bytes {
            Some(data) => self.commit(&draft, name, data),
            None if present => self.remove(name),
            None => Ok(()),
        };
        result.and_then(|_| self.dir.sync_all())
    }
}
impl Profile {
    fn remove(&self, name: &str) -> io::Result<()> {
        unlinkat(&self.dir, name, AtFlags::empty()).map_err(Into::into)
    }

    fn commit(&self, draft: &str, name: &str, data: &[u8]) -> io::Result<()> {
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW;
        openat(&self.dir, draft, flags, Mode::RUSR | Mode::WUSR)
            .map(File::from)
            .map_err(io::Error::from)
            .and_then(|mut file| file.write_all(data).and_then(|_| file.sync_all()))
            .and_then(|_| renameat(&self.dir, draft, &self.dir, name).map_err(Into::into))
    }
}
