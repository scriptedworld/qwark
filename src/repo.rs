//! Which branch is checked out, read from the repository's files.
//!
//! git is never run to find out. An alias in a repository's own `.git/config`
//! executes on a plain git invocation, and the subject of the gate can write
//! that file, so asking git would run the subject's code inside the judge.

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::reach::clean;
use crate::text::system;

/// How a `HEAD` on a branch begins. One that does not holds a commit.
const HEAD_PREFIX: &str = "ref: refs/heads/";

/// How a `.git` that is a file, as in a worktree, names the real directory.
const GITDIR_PREFIX: &str = "gitdir:";

/// The most that is read of a state file. The real ones are one short line.
const MAX_STATE: u64 = 4096;

/// What could not be established, each a different fact about the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoError {
    /// There is no repository here or above.
    NoRepository,
    /// A commit is checked out and not a branch.
    Detached,
    /// There is a repository and its state cannot be read.
    Unreadable(String),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRepository => write!(f, "no repository at or above this directory"),
            Self::Detached => write!(f, "no branch is checked out"),
            Self::Unreadable(why) => write!(f, "repository state could not be read: {why}"),
        }
    }
}

impl std::error::Error for RepoError {}

/// The branch checked out by the repository at or above `dir`.
///
/// # Errors
///
/// When there is no repository, no branch, or no reading it.
pub fn branch(dir: &Path) -> Result<String, RepoError> {
    let head = read_state(&locate(dir)?.join("HEAD"))?;
    let name = head.strip_prefix(HEAD_PREFIX).map(str::trim);
    match name {
        Some(name) if !name.is_empty() => Ok(name.to_owned()),
        _ => Err(RepoError::Detached),
    }
}

fn locate(dir: &Path) -> Result<PathBuf, RepoError> {
    let unreadable = |why: std::io::Error| RepoError::Unreadable(system(&why));
    let start = std::path::absolute(dir).map_err(unreadable)?;
    for above in start.ancestors() {
        let marker = above.join(".git");
        match std::fs::metadata(&marker) {
            Ok(found) if found.is_dir() => return Ok(marker),
            Ok(_) => return redirected(above, &marker),
            Err(_) => {}
        }
    }
    Err(RepoError::NoRepository)
}

/// The directory a `.git` file names, relative to where the file is.
fn redirected(dir: &Path, marker: &Path) -> Result<PathBuf, RepoError> {
    let content = read_state(marker)?;
    let target = content.strip_prefix(GITDIR_PREFIX).map(str::trim);
    match target {
        Some(target) if !target.is_empty() => Ok(clean(&dir.join(target))),
        _ => {
            let why = format!("{} names no gitdir", marker.display());
            Err(RepoError::Unreadable(why))
        }
    }
}

fn read_state(path: &Path) -> Result<String, RepoError> {
    let mut content = String::new();
    let read = File::open(path).and_then(|f| f.take(MAX_STATE).read_to_string(&mut content));
    read.map_err(|why| {
        let why = format!("reading {}: {}", path.display(), system(&why));
        RepoError::Unreadable(why)
    })?;
    Ok(content.trim().to_owned())
}
