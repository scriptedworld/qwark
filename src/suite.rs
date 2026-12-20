//! Judging the rule-set cases under a directory, and reporting on them as a
//! result envelope. `rules/testdata/README.md` says how they are laid out.
//!
//! A run fails on a case that gets another verdict than its directory's, on a
//! rule no case triggers and on a rule no case holds quiet. A rule that can
//! never fire and one that fires on everything both read like one that works.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::path::Path;

use serde::Serialize;

use crate::reach::clean;
use crate::rules::{Action, Context, Outcome, Set};
use crate::shell::parse;
use crate::text::system;

/// Where a case's call comes from when it does not say.
const DEFAULT_CWD: &str = "/srv/project";

/// Why a directory is not a suite at all, which is not a suite that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuiteError {
    /// No set is listed.
    NoSets,
    /// There are no cases.
    NoCases,
    /// A case is filed under a set with no listing.
    UnknownSet(String),
    /// A case is filed under something that is not a verdict.
    NoVerdict(String),
    /// A file could not be read, or a set will not load.
    Unreadable(String),
}

impl fmt::Display for SuiteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSets => write!(f, "no <set>/set.txt under the case directory"),
            Self::NoCases => {
                write!(f, "no <set>/<verdict>/*.cmd under the case directory")
            }
            Self::UnknownSet(file) => {
                write!(f, "case names a set with no set.txt: {file}")
            }
            Self::NoVerdict(file) => write!(f, "case directory is not a verdict: {file}"),
            Self::Unreadable(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for SuiteError {}

/// One entry in an envelope's reasons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    /// `case-failed`, `rule-not-triggered` or `rule-not-quieted`.
    pub kind: &'static str,
    /// What failed, and how.
    pub message: String,
}

/// What a run counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Statistics {
    /// The cases judged.
    pub cases: usize,
    /// Those that did not hold.
    pub cases_failed: usize,
    /// The rules the sets include.
    pub rules: usize,
    /// Those some case triggered.
    pub rules_triggered: usize,
    /// Those some case held quiet.
    pub rules_quieted: usize,
}

/// The statistics, and what the run read.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Metadata {
    /// What was counted.
    pub statistics: Statistics,
    /// What was read.
    pub evidence: BTreeMap<&'static str, String>,
}

/// The result of one run, in the shape every producer writes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Envelope {
    /// Whether everything held.
    pub success: bool,
    /// Everything that did not.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<Reason>,
    /// What was counted and read.
    pub metadata: Metadata,
}

/// One case: a command, and what it has to be decided as.
struct Case {
    path: String,
    set: String,
    verdict: Action,
    name: String,
    command: String,
    headers: BTreeMap<String, Vec<String>>,
}

impl Case {
    fn header(&self, key: &str) -> &[String] {
        self.headers.get(key).map_or(&[], Vec::as_slice)
    }
}

/// The rules that did something, and those held from doing it.
#[derive(Default)]
struct Seen {
    triggered: HashSet<String>,
    quieted: HashSet<String>,
}

/// Judges every case under `dir`.
///
/// # Errors
///
/// When the directory cannot be read as a suite.
pub fn run(dir: &str) -> Result<Envelope, SuiteError> {
    let sets = load_sets(dir)?;
    let cases = load_cases(dir, &sets)?;

    let mut envelope = Envelope::default();
    envelope.metadata.evidence.insert("cases", dir.to_owned());
    let mut seen = Seen::default();
    for case in &cases {
        let problems = judge(&sets[&case.set], case, &mut seen);
        envelope.metadata.statistics.cases_failed += usize::from(!problems.is_empty());
        let failed = problems.into_iter().map(|problem| Reason {
            kind: "case-failed",
            message: format!("{}: {problem}", case.path),
        });
        envelope.reasons.extend(failed);
    }

    let rules = sets.values().flat_map(|set| &set.rules);
    let included: BTreeSet<&str> = rules.map(|rule| rule.id.as_str()).collect();
    for id in &included {
        let mut missing = |kind, held: &HashSet<String>, what: &str| {
            if !held.contains(*id) {
                let message = format!("{id}: no case {what}");
                envelope.reasons.push(Reason { kind, message });
            }
        };
        missing("rule-not-triggered", &seen.triggered, "triggered this rule");
        missing("rule-not-quieted", &seen.quieted, "held this rule quiet");
    }
    let held = |by: &HashSet<String>| included.iter().filter(|id| by.contains(**id)).count();
    let statistics = &mut envelope.metadata.statistics;
    statistics.cases = cases.len();
    statistics.rules = included.len();
    statistics.rules_triggered = held(&seen.triggered);
    statistics.rules_quieted = held(&seen.quieted);
    envelope.success = envelope.reasons.is_empty();
    Ok(envelope)
}

/// The names in a directory, sorted. One that cannot be listed has none.
fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn read(root: &Path, file: &str) -> Result<String, SuiteError> {
    let content = std::fs::read_to_string(root.join(file));
    content.map_err(|why| SuiteError::Unreadable(format!("read {file}: {}", system(&why))))
}

/// Reads every `<set>/set.txt` and loads the rule paths it names.
fn load_sets(dir: &str) -> Result<BTreeMap<String, Set>, SuiteError> {
    let root = Path::new(dir);
    let mut sets = BTreeMap::new();
    for name in names(root) {
        if !root.join(&name).join("set.txt").exists() {
            continue;
        }
        let listing = read(root, &format!("{name}/set.txt"))?;
        let lines = listing.lines().map(str::trim);
        let paths = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
        let paths: Vec<_> = paths
            .map(|line| clean(&root.join(&name).join(line)))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let set = Set::load(&paths)
            .map_err(|why| SuiteError::Unreadable(format!("set {name}: {why}")))?;
        sets.insert(name, set);
    }
    if sets.is_empty() {
        return Err(SuiteError::NoSets);
    }
    Ok(sets)
}

/// Every `<set>/<verdict>/<name>.cmd`, in order.
fn case_files(root: &Path) -> Vec<String> {
    let below = |above: &String| {
        let found = names(&root.join(above));
        let above = above.clone();
        found.into_iter().map(move |name| format!("{above}/{name}"))
    };
    let verdicts = names(root).iter().flat_map(below).collect::<Vec<_>>();
    let files = verdicts.iter().flat_map(below);
    files.filter(|file| file.ends_with(".cmd")).collect()
}

/// Reads every case, refusing one placed where the layout gives it no meaning.
fn load_cases(dir: &str, sets: &BTreeMap<String, Set>) -> Result<Vec<Case>, SuiteError> {
    let root = Path::new(dir);
    let mut cases = Vec::new();
    for path in case_files(root) {
        let body = read(root, &path)?;
        let mut parts = path.split('/');
        let (set, verdict) = (parts.next(), parts.next());
        let set = set.unwrap_or_default().to_owned();
        if !sets.contains_key(&set) {
            return Err(SuiteError::UnknownSet(path));
        }
        let action = verdict.and_then(Action::named).filter(|a| a.decides());
        let action = action.ok_or_else(|| SuiteError::NoVerdict(path.clone()))?;
        cases.push(parse_case(path, &set, action, &body));
    }
    if cases.is_empty() {
        return Err(SuiteError::NoCases);
    }
    Ok(cases)
}

/// What a case must decide is in its path, and its headers and command in its
/// body.
fn parse_case(path: String, set: &str, verdict: Action, body: &str) -> Case {
    let file = path.rsplit('/').next().unwrap_or_default();
    let name = file.trim_end_matches(".cmd");
    let name = name.split_once("--").map_or(name, |(name, _)| name);
    let mut headers = BTreeMap::new();
    let mut rest = body.trim_end_matches('\n');
    while let Some(header) = rest.strip_prefix("# ") {
        let (line, after) = header.split_once('\n').unwrap_or((header, ""));
        let (key, value) = line.split_once(':').unwrap_or((line, ""));
        let values = value.split_whitespace().map(str::to_owned).collect();
        headers.insert(key.to_owned(), values);
        rest = after;
    }
    Case {
        name: name.to_owned(),
        set: set.to_owned(),
        verdict,
        command: rest.to_owned(),
        headers,
        path,
    }
}

/// Every way one case's outcome differs from what it has to be.
fn judge(set: &Set, case: &Case, seen: &mut Seen) -> Vec<String> {
    let parsed = match parse(&case.command) {
        Ok(parsed) => parsed,
        Err(why) => return vec![format!("does not parse: {why}")],
    };
    let cwd = match case.header("cwd") {
        [cwd] => cwd.clone(),
        _ => DEFAULT_CWD.to_owned(),
    };
    let context = Context {
        cwd,
        tags: case.header("tags").iter().cloned().collect(),
        ..Context::default()
    };
    let outcome = set.evaluate(&parsed, &context);
    let fired: Vec<_> = outcome.findings.iter().map(|f| f.rule.clone()).collect();
    let mut acted = fired.clone();
    acted.extend(tag_rules(set, &outcome));

    seen.triggered.extend(acted.iter().cloned());
    let quiet = case.header("quiet").iter();
    seen.quieted
        .extend(quiet.filter(|id| !acted.contains(id)).cloned());
    compare(case, &outcome, &fired, &acted)
}

fn compare(case: &Case, outcome: &Outcome, fired: &[String], acted: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    let reasons = format!("reasons [{}]", fired.join(" "));
    if outcome.action != case.verdict {
        problems.push(format!(
            "{}, want {}; {reasons}",
            outcome.action, case.verdict
        ));
    }
    match case.name.as_str() {
        "default" => {}
        "engine" => {
            if !fired.iter().any(|id| id.starts_with("(engine)")) {
                problems.push(format!("the engine did not refuse it; {reasons}"));
            }
        }
        name => {
            if !acted.iter().any(|id| id == name) {
                problems.push(format!("{name} did not fire; {reasons}"));
            }
        }
    }
    let unfired = case.header("fires").iter().filter(|id| !fired.contains(id));
    problems.extend(unfired.map(|id| format!("{id} did not fire; {reasons}")));
    let loud = case.header("quiet").iter().filter(|id| acted.contains(id));
    problems.extend(loud.map(|id| format!("{id} fired and should not have")));
    problems
}

/// The tag rules whose change the outcome carries. One decides nothing, so it
/// is never among the reasons; setting or clearing its tag is what it does.
fn tag_rules(set: &Set, outcome: &Outcome) -> Vec<String> {
    let mut ids = Vec::new();
    for change in &outcome.tags {
        let action = if change.set {
            Action::Tag
        } else {
            Action::Untag
        };
        let rules = set.rules.iter();
        let same = rules.filter(|r| r.action == action && r.tag == change.name);
        ids.extend(same.map(|r| r.id.clone()));
    }
    ids
}
