//! What several test files need: a directory to write in, a rule set from text
//! and a verdict on a command.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use qwark::rules::{Context, LoadError, Outcome, Set};
use qwark::shell::parse;

/// A directory of its own, emptied before it is used and left for reading.
pub fn directory(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let test = std::env::current_exe().expect("a test has a file");
    let name = test.file_stem().expect("a name").to_string_lossy();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{number}"));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("removable");
    }
    std::fs::create_dir_all(&dir).expect("creatable");
    for (name, body) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("creatable");
        std::fs::write(path, body).expect("writable");
    }
    dir
}

/// A path as the command line would be given it.
pub fn text(path: &Path) -> String {
    path.to_str().expect("UTF-8").to_owned()
}

pub fn load(files: &[(&str, &str)]) -> Result<Set, LoadError> {
    Set::load(&[text(&directory(files))])
}

/// A rule set from one file's text.
pub fn rules(body: &str) -> Set {
    load(&[("00.toml", body)]).unwrap_or_else(|why| panic!("{why}\n{body}"))
}

pub fn judge(set: &Set, src: &str) -> Outcome {
    judge_in(set, src, &Context::default())
}

pub fn judge_in(set: &Set, src: &str, context: &Context) -> Outcome {
    let parsed = parse(src).unwrap_or_else(|why| panic!("{src:?}: {why}"));
    set.evaluate(&parsed, context)
}

/// The rules behind a verdict.
pub fn fired(outcome: &Outcome) -> Vec<&str> {
    outcome.findings.iter().map(|f| f.rule.as_str()).collect()
}
