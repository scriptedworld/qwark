//! Whether a path falls inside a directory, decided by components and through
//! symbolic links, never by comparing text.

use std::fmt;
use std::path::{Component, Path, PathBuf};

/// Why a path cannot be placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachError {
    /// The radius is relative, and what it is relative to is not known.
    RelativeRoot(String),
    /// The directory to resolve against is relative.
    RelativeBase(String),
}

impl fmt::Display for ReachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RelativeRoot(path) => {
                write!(f, "the blast radius is not an absolute path: {path:?}")
            }
            Self::RelativeBase(path) => write!(
                f,
                "the directory to resolve against is not absolute: {path:?}"
            ),
        }
    }
}

impl std::error::Error for ReachError {}

/// The directory a command's paths must stay inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Radius {
    root: PathBuf,
}

impl Radius {
    /// Fixes a radius at an absolute path.
    ///
    /// # Errors
    ///
    /// When the path is relative. The directory of the process asking has
    /// nothing to do with where the agent was started.
    pub fn new(root: &str) -> Result<Self, ReachError> {
        if !Path::new(root).is_absolute() {
            return Err(ReachError::RelativeRoot(root.to_owned()));
        }
        Ok(Self {
            root: resolve(&clean(Path::new(root))),
        })
    }

    /// The radius as it is compared.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether `path`, taken from `base` when relative, is inside.
    ///
    /// # Errors
    ///
    /// When `base` is relative.
    pub fn contains(&self, base: &str, path: &str) -> Result<bool, ReachError> {
        if !Path::new(base).is_absolute() {
            return Err(ReachError::RelativeBase(base.to_owned()));
        }
        let full = resolve(&clean(&Path::new(base).join(path)));
        Ok(full.starts_with(&self.root))
    }
}

/// A path with `.` and `..` taken out by its text alone.
#[must_use]
pub fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            Component::ParentDir if out.has_root() => {}
            other => out.push(other),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Follows symbolic links as far as the path exists, then puts back whatever
/// does not exist yet.
///
/// A rule about writing is asked about files not yet created, so the leaf
/// usually cannot be resolved, and a link is likelier to be a directory in the
/// middle of the path. One that cannot be resolved at all is returned as it was.
#[must_use]
pub fn resolve(path: &Path) -> PathBuf {
    if !path.is_absolute() {
        return path.to_owned();
    }
    let mut missing = Vec::new();
    let mut current = path;
    loop {
        match current.canonicalize() {
            Ok(found) => {
                let rest: PathBuf = missing.iter().rev().collect();
                return clean(&found.join(rest));
            }
            Err(why) if why.kind() != std::io::ErrorKind::NotFound => return path.to_owned(),
            Err(_) => {}
        }
        let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
            return path.to_owned();
        };
        missing.push(name);
        current = parent;
    }
}
