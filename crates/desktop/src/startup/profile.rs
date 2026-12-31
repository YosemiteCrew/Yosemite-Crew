//! Single writer, pinned to a private per-account directory. Never resolve a
//! renderer-supplied path. Directory-relative operations survive parent renames.
use super::{FileKind, Storage};
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, flock, openat, renameat, unlinkat};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub struct Profile {
    dir: File,
    uid: u32,
    pub(super) root: PathBuf,
}

fn invalid() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn private_owner(meta: &std::fs::Metadata) -> io::Result<u32> {
    if meta.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    Ok(meta.uid())
}

impl Profile {
    /// The caller must provision an exclusive absolute profile for this
    /// principal. Legacy sessions contain no independent proof of identity.
    pub fn bind(root: &Path) -> io::Result<Self> {
        let dir = crate::cache::directory(root).map_err(|_| invalid())?;
        let uid = private_owner(&dir.metadata()?)?;
        flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self {
            root: root.into(),
            dir,
            uid,
        })
    }

    /// Only this factory can duplicate the pinned descriptor. Each call
    /// starts with an independent nonblocking exclusive claim.
    pub fn pair<'a>(
        root: &Path,
        owner: u32,
        policy: &crate::navigation::Navigation,
        provider: &'a dyn crate::cache::Platform,
        id: &'a [u8],
    ) -> io::Result<(Self, crate::cache::Cache<'a>)> {
        let profile = Self::bind(root)?;
        if profile.uid != owner {
            return Err(invalid());
        }
        let allowed: Vec<_> = policy.offline_origins().collect();
        let guard = profile.dir.try_clone()?;
        let cache = crate::cache::Cache::memory(root, &allowed)
            .and_then(|cache| cache.attach(guard, provider, id))
            .map_err(|_| invalid())?;
        profile.check()?;
        Ok((profile, cache))
    }

    fn check(&self) -> io::Result<()> {
        let m = crate::cache::verify_profile(&self.dir, &self.root).map_err(|_| invalid())?;
        private_owner(&m).and_then(|owner| (owner == self.uid).then_some(()).ok_or_else(invalid))
    }

    fn existing(&self, name: &str) -> io::Result<Option<File>> {
        self.check()?;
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
