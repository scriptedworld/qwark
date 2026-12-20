//! The command line. Every stream is a parameter, so a test drives all of it.
//!
//! A failed write to one of them is dropped where it is made: the message has
//! nowhere else to go, and replacing it with news that printing did not work
//! would lose the one that mattered. The hook's answer is the exception, and
//! `hook` sees to it.

use std::io::{self, Read, Write};
use std::process::ExitCode;

use crate::audit::{self, Entry};
use crate::hook::{self, Decision};
use crate::rules::{Action, Context, Set};
use crate::shell::{Parsed, outline, parse};
use crate::text::{flat, json_escapes, quote};
use crate::{gate, suite};

/// The help text, and the only description of the command line.
pub const USAGE: &str = "qwark, a parsing gate for Claude Code's Bash tool

usage:
  qwark ast [--debug] [command]   outline the syntax tree of a command
  qwark facts [command]           list the properties a command establishes
  qwark rules PATH...             load rule files and report what they hold
  qwark judge [--agent=T] [--cwd=DIR] RULES COMMAND...
                                  judge a command against a rule set, as the
                                  agent type T and from directory DIR; default
                                  agent none is the main session
  qwark hook RULES...             run as the PreToolUse hook: read one call
                                  from stdin, judge it, answer on stdout
  qwark cases DIR                 judge every case under DIR and print a
                                  result envelope; fails on a wrong verdict
                                  and on any rule no case triggers
  qwark help                      this text

With no command argument, ast and facts read the command from stdin. --debug
prints the raw node structs instead of the outline.

Every real call carries a working directory, so a rule with a cwd clause is
inert until --cwd names one. It is not defaulted: where qwark happens to be
standing is not where the call came from.
";

const OK: u8 = 0;
const ERROR: u8 = 1;
const USAGE_ERROR: u8 = 2;

/// The process's standard streams, or a test's.
pub struct Streams<'a> {
    /// Standard input.
    pub input: &'a mut dyn Read,
    /// Standard output.
    pub out: &'a mut dyn Write,
    /// Standard error.
    pub err: &'a mut dyn Write,
}

/// Runs this process's own command line.
///
/// An argument that is not UTF-8 is refused with the status that blocks, since
/// a command read with some of it replaced is not the command that would run.
pub fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).map(|arg| arg.into_string());
    let args: Result<Vec<String>, _> = args.collect();
    let (mut input, mut out, mut err) = (io::stdin(), io::stdout(), io::stderr());
    let Ok(args) = args else {
        let _ = writeln!(err, "qwark: an argument is not UTF-8");
        return ExitCode::from(USAGE_ERROR);
    };
    ExitCode::from(run(
        &args,
        &mut Streams {
            input: &mut input,
            out: &mut out,
            err: &mut err,
        },
    ))
}

/// Runs one command line and returns its exit status: 0, 1 where it could not
/// be done, and 2 where it made no sense.
pub fn run(args: &[String], streams: &mut Streams<'_>) -> u8 {
    let Some((name, rest)) = args.split_first() else {
        let _ = write!(streams.err, "{USAGE}");
        return USAGE_ERROR;
    };
    match name.as_str() {
        "ast" => print_outline(rest, streams),
        "facts" => print_facts(rest, streams),
        "rules" => print_rules(rest, streams),
        "judge" => print_judgement(rest, streams),
        "hook" => run_hook(rest, streams),
        "cases" => run_cases(rest, streams),
        "help" | "-h" | "--help" => {
            let _ = write!(streams.out, "{USAGE}");
            OK
        }
        _ => {
            let unknown = quote(name);
            let _ = write!(streams.err, "qwark: unknown command {unknown}\n\n{USAGE}");
            USAGE_ERROR
        }
    }
}

fn fails(streams: &mut Streams<'_>, why: &str) -> u8 {
    let _ = writeln!(streams.err, "qwark: {why}");
    ERROR
}

fn print_outline(args: &[String], streams: &mut Streams<'_>) -> u8 {
    let debug = args.first().is_some_and(|a| a == "--debug");
    let parsed = match read_command(&args[usize::from(debug)..], streams) {
        Ok(parsed) => parsed,
        Err(why) => return fails(streams, &why),
    };
    let _ = if debug {
        writeln!(streams.out, "{:#?}", parsed.file)
    } else {
        write!(streams.out, "{}", outline(&parsed))
    };
    OK
}

fn print_facts(args: &[String], streams: &mut Streams<'_>) -> u8 {
    let parsed = match read_command(args, streams) {
        Ok(parsed) => parsed,
        Err(why) => return fails(streams, &why),
    };
    for found in parsed.facts().all() {
        let (fact, line, col, text) = (found.fact, found.line, found.col, &found.text);
        let _ = writeln!(streams.out, "{fact:<26} {line}:{col:<3} │ {text}");
    }
    OK
}

/// The command from the arguments, joined as an unquoted one was split, or from
/// standard input where there are none.
fn read_command(args: &[String], streams: &mut Streams<'_>) -> Result<Parsed, String> {
    let mut src = args.join(" ");
    if args.is_empty() {
        let read = streams.input.read_to_string(&mut src);
        read.map_err(|why| format!("reading command from stdin: {why}"))?;
    }
    parse(&src).map_err(|why| why.to_string())
}

/// Says what a rule set holds, so that one can be found wrong before it is why
/// every command fails.
fn print_rules(paths: &[String], streams: &mut Streams<'_>) -> u8 {
    let set = match Set::load(paths) {
        Ok(set) => set,
        Err(why) => return fails(streams, &why.to_string()),
    };
    let out = &mut *streams.out;
    let _ = writeln!(out, "shells:       {}", set.shell.allow.join(", "));
    let _ = writeln!(out, "groups:       {}", set.groups.len());
    let _ = writeln!(out, "declarations: {}", set.commands.len());
    let _ = writeln!(out, "rules:        {}", set.rules.len());
    for action in Action::ALL {
        let count = set.rules.iter().filter(|r| r.action == action).count();
        if count > 0 {
            let _ = writeln!(out, "  {action:<6}      {count}");
        }
    }
    OK
}

/// Judges one command and prints the verdict with every reason for it, so that
/// a rule can be tried before it is why a command failed.
fn print_judgement(args: &[String], streams: &mut Streams<'_>) -> u8 {
    let (args, context) = context_of(args);
    let (paths, words) = split(args);
    if paths.is_empty() || words.is_empty() {
        let _ = writeln!(streams.err, "qwark: judge wants a rules path and a command");
        return USAGE_ERROR;
    }
    let set = match Set::load(paths) {
        Ok(set) => set,
        Err(why) => return fails(streams, &why.to_string()),
    };
    let out = &mut *streams.out;
    let parsed = match parse(&words.join(" ")) {
        Ok(parsed) => parsed,
        Err(why) => {
            let _ = writeln!(out, "deny\n  (engine) unparseable: {why}");
            return OK;
        }
    };
    let outcome = set.evaluate(&parsed, &context);
    let _ = writeln!(out, "{}", outcome.action);
    for finding in &outcome.findings {
        let _ = writeln!(out, "  {:<34} {}", finding.rule, flat(&finding.reason));
        if !finding.cause.is_empty() {
            let _ = writeln!(out, "  {:<34} caused by: {}", "", finding.cause);
        }
    }
    for tag in &outcome.tags {
        let _ = writeln!(
            out,
            "  tag {:<30} set={} ttl={}",
            tag.name, tag.set, tag.ttl
        );
    }
    OK
}

/// Takes the agent and the directory off the front of the arguments, and only
/// off the front: what follows the rules path may be the command, and taking an
/// argument out of it would judge something other than what was typed.
///
/// No agent is the main session, which is a caller. No directory is one the
/// hook never sees, so a rule with a `cwd` clause looks inert without it.
fn context_of(mut args: &[String]) -> (&[String], Context) {
    let mut context = Context::default();
    while let Some((first, rest)) = args.split_first() {
        if let Some(agent) = first.strip_prefix("--agent=") {
            agent.clone_into(&mut context.agent);
        } else if let Some(cwd) = first.strip_prefix("--cwd=") {
            cwd.clone_into(&mut context.cwd);
        } else {
            break;
        }
        args = rest;
    }
    (args, context)
}

/// The rule paths and the command. Everything before `--` is a rule path, and
/// with no `--` the first argument is the only one.
fn split(args: &[String]) -> (&[String], &[String]) {
    match args.iter().position(|arg| arg == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => args.split_at(args.len().min(1)),
    }
}

/// Runs as the hook. With no rule paths it exits 2, which blocks: qwark has not
/// decided anything, and every other failing status lets the command run.
fn run_hook(paths: &[String], streams: &mut Streams<'_>) -> u8 {
    if paths.is_empty() {
        let _ = writeln!(
            streams.err,
            "qwark: hook wants at least one rules path\n\
             Without one there is no policy, and qwark has not decided anything."
        );
        return USAGE_ERROR;
    }
    let Streams { input, out, err } = streams;
    let set = match Set::load(paths) {
        Ok(set) => set,
        Err(why) => {
            let reason = unloadable(&why.to_string());
            return hook::run(*input, *out, *err, |_| (Decision::Deny, reason));
        }
    };
    let mut unrecorded = String::new();
    let status = hook::run(*input, *out, *err, |request| {
        let judged = gate::judge(&set, request);
        unrecorded = record(&set, request, &judged);
        (judged.decision, judged.reason)
    });
    let _ = write!(err, "{unrecorded}");
    status
}

/// Writes a decision down, and returns what to say where it could not be. The
/// verdict stands either way.
fn record(set: &Set, request: &hook::Request, judged: &gate::Judgement) -> String {
    let said = |field: &Option<String>| field.clone().unwrap_or_default();
    let command = request.bash().ok().and_then(|call| call.command);
    let entry = Entry {
        at: audit::now(),
        rule_set: set.digest.clone(),
        decision: judged.decision.name().to_owned(),
        action: judged.action.name().to_owned(),
        tool: said(&request.tool_name),
        command: command.unwrap_or_default(),
        rules: judged.rules.clone(),
        agent: said(&request.agent_type),
        cwd: said(&request.cwd),
        session: said(&request.session_id),
    };
    let mut log = match audit::open(&audit::default_path()) {
        Ok(log) => log,
        Err(why) => return format!("qwark could not open its log: {why}\n"),
    };
    audit::record(&entry, &mut log).map_or_else(
        |why| format!("qwark could not record its decision: {why}\n"),
        |()| String::new(),
    )
}

/// The reason a broken rule set gives for permitting nothing. A typo refuses
/// every command until it is fixed, so it says where and names a way out that
/// does not itself need Bash.
fn unloadable(why: &str) -> String {
    format!(
        "qwark's rule set will not load, so nothing is permitted:\n  {why}\n\
         Fix the rule file with the Edit tool; that does not require Bash."
    )
}

/// Judges a directory of cases and prints the envelope, whichever way it went.
fn run_cases(args: &[String], streams: &mut Streams<'_>) -> u8 {
    let [dir] = args else {
        let _ = write!(
            streams.err,
            "qwark cases: want one case directory\n\n{USAGE}"
        );
        return USAGE_ERROR;
    };
    let envelope = match suite::run(dir) {
        Ok(envelope) => envelope,
        Err(why) => {
            let _ = writeln!(streams.err, "qwark cases: {why}");
            return ERROR;
        }
    };
    match serde_json::to_string_pretty(&envelope) {
        Ok(encoded) => {
            let _ = writeln!(streams.out, "{}", json_escapes(&encoded));
        }
        Err(why) => {
            let _ = writeln!(streams.err, "qwark cases: {why}");
            return ERROR;
        }
    }
    if envelope.success { OK } else { ERROR }
}
