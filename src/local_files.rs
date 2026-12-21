//! Capability-style local file reads for Telegram's optional --local server.
use std::{
    io,
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use rustix::fs::{Mode, OFlags, open, openat};

/// Explicit mapping of a server-visible absolute directory to a local volume.
/// Paths are resolved relative to an open directory descriptor.
#[derive(Clone)]
pub struct LocalFileMapping {
    server_root: PathBuf,
    local_root: Arc<OwnedFd>,
}

impl std::fmt::Debug for LocalFileMapping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalFileMapping").finish_non_exhaustive()
    }
}

fn rejected() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "local Bot API path rejected",
    )
}

const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn valid_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path != Path::new("/")
        && path
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
}

fn open_root(path: &Path) -> io::Result<OwnedFd> {
    let mut directory = open("/", DIRECTORY_FLAGS, Mode::empty())?;
    for component in path.components() {
        if let Component::Normal(name) = component {
            directory = openat(&directory, name, DIRECTORY_FLAGS, Mode::empty())?;
        }
    }
    Ok(directory)
}

impl LocalFileMapping {
    /// Configure an explicit server path prefix and the corresponding real
    /// local directory. The caller must trust both the server and the volume.
    pub fn new(server_root: impl AsRef<Path>, local_root: impl AsRef<Path>) -> io::Result<Self> {
        let server_root = server_root.as_ref();
        let local_root = local_root.as_ref();
        if !valid_absolute(server_root) || !valid_absolute(local_root) {
            return Err(rejected());
        }
        Ok(Self {
            server_root: server_root.to_path_buf(),
            local_root: Arc::new(open_root(local_root)?),
        })
    }

    fn open_regular(&self, path: &str) -> io::Result<std::fs::File> {
        let path = Path::new(path);
        if !valid_absolute(path) {
            return Err(rejected());
        }
        let relative = path
            .strip_prefix(&self.server_root)
            .map_err(|_| rejected())?;
        let mut components = relative.components().peekable();
        let mut directory = self.local_root.try_clone()?;
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(rejected());
            };
            if components.peek().is_some() {
                directory = openat(&directory, name, DIRECTORY_FLAGS, Mode::empty())?;
            } else {
                let fd = openat(
                    &directory,
                    name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )?;
                let file = std::fs::File::from(fd);
                if !file.metadata()?.is_file() {
                    return Err(rejected());
                }
                return Ok(file);
            }
        }
        Err(rejected())
    }

    /// Open a local getFile result without reading the whole file into memory.
    /// No source path is included in errors; the caller owns the returned file.
    pub async fn open_download(&self, server_path: &str) -> io::Result<tokio::fs::File> {
        let mapping = self.clone();
        let server_path = server_path.to_owned();
        let file = tokio::task::spawn_blocking(move || mapping.open_regular(&server_path))
            .await
            .map_err(|_| io::Error::other("local Bot API file open failed"))??;
        Ok(tokio::fs::File::from_std(file))
    }
}

pub(crate) fn download_error(error: io::Error) -> teloxide::DownloadError {
    // Destination writers can supply custom error text containing paths.
    // Preserve the error kind without exposing arbitrary diagnostic strings.
    let message = match error.kind() {
        io::ErrorKind::NotFound => "local Bot API file or volume not found",
        io::ErrorKind::PermissionDenied => "local Bot API path rejected or permission denied",
        io::ErrorKind::NotADirectory => "local Bot API path component is not a directory",
        _ => "local Bot API file I/O failed",
    };
    let sanitized = match error.raw_os_error() {
        Some(code) => io::Error::from_raw_os_error(code),
        None => io::Error::new(error.kind(), message),
    };
    teloxide::DownloadError::Io(Arc::new(sanitized))
}

pub(crate) fn not_configured() -> teloxide::DownloadError {
    teloxide::DownloadError::Io(Arc::new(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "local Bot API volume not configured",
    )))
}

pub(crate) fn validate_cloud_path(path: &str) -> io::Result<()> {
    // Relative Bot API file paths are not URLs or host filesystem paths.
    if path.is_empty()
        || path.contains(['\\', ':', '?', '#', '%'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(rejected());
    }
    Ok(())
}
