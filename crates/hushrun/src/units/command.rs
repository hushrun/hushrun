//! \[C-32\] What every recognizer reads of a COMMAND the same way, beside the registry
//! ([`super::adapter::RECOGNIZED`]).

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

/// The program `word` names: its file name, without its directory and without a Windows `.exe`,
/// `.cmd` or `.bat`, in any case; \[C-32\] on Windows, whose file system ignores case, in lower
/// case, so that `MVN.CMD` is `mvn` there.
pub fn program_name(word: &str) -> Cow<'_, str> {
    program_name_on(word, cfg!(windows))
}

/// [`program_name`] on a file system that ignores case (`folds`) or not.
fn program_name_on(word: &str, folds: bool) -> Cow<'_, str> {
    let file = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let mut name = file;
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(at) = file.len().checked_sub(ext.len())
            && at > 0
            && file.is_char_boundary(at)
            && file[at..].eq_ignore_ascii_case(ext)
        {
            name = &file[..at];
            break;
        }
    }
    if folds && name.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    }
}

/// \[C-32, ADR 0178\] One change a launcher before COMMAND's program makes to that program's
/// environment: `env NAME=value` sets, `env -u NAME` unsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Set(String, String),
    Unset(String),
}

impl Edit {
    /// The variable it changes.
    pub fn name(&self) -> &str {
        match self {
            Edit::Set(name, _) | Edit::Unset(name) => name,
        }
    }
}

/// \[C-32, ADR 0178\] What COMMAND starts, read through the launchers before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch<'a> {
    /// The words of the program the launchers start (COMMAND itself when it starts with none), and
    /// the changes they make to its environment, in the order they make them.
    Starts {
        program: &'a [String],
        edits: Vec<Edit>,
    },
    /// A launcher whose effect on the program, or on what hushrun gives it, hushrun can't tell:
    /// why, as the run says it after `test files aren't observed: `.
    Opaque(String),
}

/// \[C-32, ADR 0178\] The one reading of the launchers before COMMAND's program, which every
/// recognizer, every tool an adapter starts and every key that holds a variable go by: `env`
/// with `NAME=value`, `-u NAME`, `--unset=NAME` and `--`; `nice`, `time`, `timeout DURATION`,
/// `nohup`, `stdbuf`, `command` and `exec`, each with the options that only say how it starts
/// the program; and any of them before another. Opaque for `env -i` (which clears what hushrun
/// gives), `env -S`, `env -C`, and any option hushrun doesn't know. A launcher with no program
/// after it starts none: it is COMMAND's program itself. Only recognizing and the environment
/// read it: a unit's key holds COMMAND as written (C-31).
pub fn launch(command: &[String]) -> Launch<'_> {
    let mut program = command;
    let mut edits = Vec::new();
    loop {
        match peel(program) {
            Peeled::Not => break,
            Peeled::Opaque(why) => return Launch::Opaque(why),
            Peeled::Starts(at, more) => {
                program = &program[at..];
                edits.extend(more);
            }
        }
    }
    Launch::Starts { program, edits }
}

/// What one launcher at the start of `words` came to.
enum Peeled {
    /// `words` doesn't start with a launcher that starts a program.
    Not,
    /// The program starts at this word, with these changes to its environment.
    Starts(usize, Vec<Edit>),
    Opaque(String),
}

/// \[ADR 0178\] An option of a launcher other than `env`: one that takes no value, or one that
/// takes the next word, or `=value`, or the rest of its own word when it is one letter.
struct Opts {
    flags: &'static [&'static str],
    valued: &'static [&'static str],
}

impl Opts {
    /// How many words the option at `words[0]` takes, itself included; `None` for one it doesn't
    /// know.
    fn width(&self, words: &[String]) -> Option<usize> {
        let word = words[0].as_str();
        if self.flags.contains(&word) {
            return Some(1);
        }
        if self.valued.contains(&word) {
            return (words.len() > 1).then_some(2);
        }
        let named = word.split_once('=').map(|(name, _)| name);
        if named.is_some_and(|name| name.starts_with("--") && self.valued.contains(&name)) {
            return Some(1);
        }
        // `-n10`, `-oL`: a one-letter option with its value in the same word.
        let short = word.get(..2)?;
        (!word.starts_with("--") && word.len() > 2 && self.valued.contains(&short)).then_some(1)
    }
}

/// The options of each launcher but `env` that only say how it starts its program.
fn options_of(name: &str) -> Option<Opts> {
    Some(match name {
        "nice" => Opts {
            flags: &[],
            valued: &["-n", "--adjustment"],
        },
        "time" => Opts {
            flags: &[
                "-p",
                "-l",
                "-h",
                "-a",
                "-v",
                "-q",
                "--portability",
                "--verbose",
                "--quiet",
                "--append",
            ],
            valued: &["-f", "-o", "--format", "--output"],
        },
        "timeout" => Opts {
            flags: &[
                "-v",
                "-f",
                "-p",
                "--verbose",
                "--foreground",
                "--preserve-status",
            ],
            valued: &["-s", "-k", "--signal", "--kill-after"],
        },
        "stdbuf" => Opts {
            flags: &[],
            valued: &["-i", "-o", "-e", "--input", "--output", "--error"],
        },
        "nohup" | "command" | "exec" => Opts {
            flags: &[],
            valued: &[],
        },
        _ => return None,
    })
}

/// \[ADR 0178\] The launcher at the start of `words`, if it is one and starts a program.
fn peel(words: &[String]) -> Peeled {
    let Some(first) = words.first() else {
        return Peeled::Not;
    };
    let name = program_name(first);
    if name == "env" {
        return peel_env(words);
    }
    let Some(opts) = options_of(&name) else {
        return Peeled::Not;
    };
    let mut at = 1;
    while let Some(word) = words.get(at) {
        if word == "--" {
            at += 1;
            break;
        }
        if !word.starts_with('-') || word == "-" {
            break;
        }
        // `nice -10`: the old form of `-n 10`.
        if name == "nice" && word[1..].bytes().all(|b| b.is_ascii_digit()) && word.len() > 1 {
            at += 1;
            continue;
        }
        match opts.width(&words[at..]) {
            Some(width) => at += width,
            None => {
                return Peeled::Opaque(format!(
                    "hushrun doesn't know what {name}'s {word} does to the test runner it starts"
                ));
            }
        }
    }
    // `timeout`'s duration comes before its program.
    if name == "timeout" {
        at += 1;
    }
    match words.get(at) {
        Some(_) => Peeled::Starts(at, Vec::new()),
        None => Peeled::Not,
    }
}

/// \[ADR 0178\] `env`'s options, then its assignments, then the program.
fn peel_env(words: &[String]) -> Peeled {
    let mut edits = Vec::new();
    let mut at = 1;
    while let Some(word) = words.get(at).map(String::as_str) {
        if word == "--" {
            at += 1;
            break;
        }
        if !word.starts_with('-') {
            break;
        }
        let unset = match word {
            "-u" | "--unset" => {
                at += 1;
                words.get(at).cloned()
            }
            _ => word
                .strip_prefix("--unset=")
                .or_else(|| word.strip_prefix("-u").filter(|_| !word.starts_with("--")))
                .map(str::to_string),
        };
        if let Some(name) = unset {
            if name.is_empty() {
                return Peeled::Opaque("env -u names no variable".into());
            }
            edits.push(Edit::Unset(name));
            at += 1;
            continue;
        }
        let why = match word {
            "-i" | "-" | "--ignore-environment" => {
                "env -i clears what hushrun gives the test runner; start it without -i".to_string()
            }
            _ if word.starts_with("-S") || word.starts_with("--split-string") => {
                "env -S splits its own words, which hushrun doesn't read; give them as words of COMMAND".to_string()
            }
            _ if word.starts_with("-C") || word.starts_with("--chdir") => {
                "env -C starts the test runner in another directory than COMMAND's".to_string()
            }
            _ => format!("hushrun doesn't know what env's {word} does to the test runner it starts"),
        };
        return Peeled::Opaque(why);
    }
    while let Some((name, value)) = words
        .get(at)
        .filter(|w| !w.starts_with('-') && !w.starts_with('='))
        .and_then(|w| w.split_once('='))
    {
        edits.push(Edit::Set(name.to_string(), value.to_string()));
        at += 1;
    }
    match words.get(at) {
        None => Peeled::Not,
        // `env A=1 -u B go`: env starts a program named `-u`.
        Some(word) if word.starts_with('-') => Peeled::Opaque(format!(
            "env starts a program named {word}: put env's options before its assignments"
        )),
        Some(_) => Peeled::Starts(at, edits),
    }
}

/// COMMAND's program, read through its launchers ([`launch`]): what recognizers read. COMMAND
/// itself when a launcher is opaque, which [`super::adapter::choose_kept`] says why of.
pub fn without_env(command: &[String]) -> &[String] {
    match launch(command) {
        Launch::Starts { program, .. } => program,
        Launch::Opaque(_) => command,
    }
}

/// \[C-32\] The changes COMMAND's launchers make to its program's environment, in order
/// ([`launch`]): what that program's environment has beside hushrun's. None when COMMAND starts
/// with no launcher, or with one that is opaque.
pub fn assignments(command: &[String]) -> Vec<Edit> {
    match launch(command) {
        Launch::Starts { edits, .. } => edits,
        Launch::Opaque(_) => Vec::new(),
    }
}

/// \[C-32\] A variable as COMMAND's environment has it: the last change COMMAND's launchers make
/// to it (`assigned`, [`assignments`]), set or unset, over hushrun's environment; `None` when
/// unset. The one lookup every adapter and key makes of COMMAND's environment.
pub fn variable_os(assigned: &[Edit], name: &str) -> Option<OsString> {
    match assigned.iter().rev().find(|edit| edit.name() == name) {
        Some(Edit::Set(_, value)) => Some(OsString::from(value)),
        Some(Edit::Unset(_)) => None,
        None => std::env::var_os(name),
    }
}

/// \[C-32\] [`variable_os`] as text (lossy where it isn't UTF-8). \[ADR 0095, 0096\] Every key
/// that holds a variable's value looks it up so.
pub fn variable(assigned: &[Edit], name: &str) -> Option<String> {
    variable_os(assigned, name).map(|v| v.to_string_lossy().into_owned())
}

/// \[C-32\] The one way an adapter starts a tool of its own for COMMAND (Cargo's plan build and
/// `cargo metadata`, `go env` and `go list`, `swift package describe`, CTest's listing): `program`
/// in `cwd`, with the changes COMMAND's launchers make (`assigned`, [`assignments`]) over
/// hushrun's environment, in order, as COMMAND's program will have them, and without hushrun's
/// `HUSHRUN_UNITS`. The caller adds the tool's arguments and what else it needs.
pub fn tool(program: impl AsRef<OsStr>, cwd: &Path, assigned: &[Edit]) -> Command {
    let mut command = Command::new(program);
    command.current_dir(cwd);
    for edit in assigned {
        match edit {
            Edit::Set(name, value) => command.env(name, value),
            Edit::Unset(name) => command.env_remove(name),
        };
    }
    command.env_remove(super::runner::UNITS_VAR);
    command
}

/// A test runner a wrapper COMMAND's text can start by name: pytest, which any COMMAND nobody else
/// takes gets, and the two hushrun can only get into through `PATH` ([`super::program`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runner {
    /// `pytest`, `py.test`, `tox` or `nox`.
    Pytest,
    /// `ctest`.
    Ctest,
    /// `swift test` or `swift-test`.
    SwiftTest,
    /// \[ADR 0119\] `meson test`.
    MesonTest,
    /// \[ADR 0121\] `xcodebuild` with a `test` action.
    Xcodebuild,
}

const RUNNERS: [Runner; 5] = [
    Runner::Pytest,
    Runner::Ctest,
    Runner::SwiftTest,
    Runner::MesonTest,
    Runner::Xcodebuild,
];

impl Runner {
    /// Whether `words` name this runner: pytest's in any form, a program on `PATH` by its name
    /// alone (a path to it goes round hushrun's program).
    fn started_by(self, words: &[&str]) -> bool {
        match self {
            Runner::Pytest => words
                .iter()
                .any(|w| matches!(&*program_name(w), "pytest" | "py.test" | "tox" | "nox")),
            Runner::Ctest => words.contains(&"ctest"),
            Runner::SwiftTest => {
                words.contains(&"swift-test") || words.windows(2).any(|w| w == ["swift", "test"])
            }
            Runner::MesonTest => words.windows(2).any(|w| w == ["meson", "test"]),
            Runner::Xcodebuild => words.contains(&"xcodebuild") && words.contains(&"test"),
        }
    }
}

/// The text of a **wrapper** COMMAND, one that starts other commands from text of its own: a
/// shell's `-c` line (`sh`, `bash`, `zsh`, `dash`, `ksh`); a script that starts with `#!`, named by
/// its path (its first 256 KiB); `make` or `gmake` with its Makefile (`GNUmakefile`, `makefile` or
/// `Makefile`, in `-C`'s directory or COMMAND's). `None` for any other COMMAND.
pub fn wrapper_text(command: &[String], cwd: &Path) -> Option<String> {
    let first = command.first()?;
    let rest = &command[1..];
    match &*program_name(first) {
        "sh" | "bash" | "zsh" | "dash" | "ksh" => {
            let at = rest
                .iter()
                .position(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('c'))?;
            rest.get(at + 1).cloned()
        }
        "make" | "gmake" => {
            let dir = rest
                .windows(2)
                .find(|w| w[0] == "-C")
                .map_or_else(|| cwd.to_path_buf(), |w| cwd.join(&w[1]));
            let makefile = ["GNUmakefile", "makefile", "Makefile"]
                .iter()
                .map(|f| dir.join(f))
                .find(|p| p.is_file())?;
            Some(String::from_utf8_lossy(&std::fs::read(makefile).ok()?).into_owned())
        }
        _ => {
            let path = cwd.join(first);
            if !first.contains('/') || !path.is_file() {
                return None;
            }
            let mut bytes = std::fs::read(&path).ok()?;
            bytes.truncate(256 * 1024);
            bytes
                .starts_with(b"#!")
                .then(|| String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

/// \[C-32\] The one rule for a wrapper COMMAND ([`wrapper_text`]) and an adapter that loads through
/// `PATH`: it is that adapter's when the wrapper's own text starts `runner` by name and no other
/// runner of [`Runner`]'s. Any other wrapper stays with the adapter every other COMMAND gets.
pub fn wrapper_starts(command: &[String], cwd: &Path, runner: Runner) -> bool {
    let Some(text) = wrapper_text(command, cwd) else {
        return false;
    };
    let words: Vec<&str> = text
        .split(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`' | '"' | '\'')
        })
        .filter(|w| !w.is_empty())
        .collect();
    runner.started_by(&words)
        && RUNNERS
            .iter()
            .filter(|other| **other != runner)
            .all(|other| !other.started_by(&words))
}

/// \[ADR 0089, 0090\] The path a wrapper COMMAND's text starts `runner` by, when it starts it by
/// a path and never by its name, and no other runner: it goes round the program hushrun puts on
/// `PATH`, as a COMMAND that starts it by its path does.
pub fn wrapper_starts_by_path(command: &[String], cwd: &Path, runner: Runner) -> Option<String> {
    let text = wrapper_text(command, cwd)?;
    let words: Vec<&str> = text
        .split(|c: char| {
            c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '`' | '"' | '\'')
        })
        .filter(|w| !w.is_empty())
        .collect();
    if runner.started_by(&words) || RUNNERS.iter().any(|other| other.started_by(&words)) {
        return None;
    }
    let by_path = |at: usize| {
        let word = words[at];
        word.contains(['/', '\\']).then(|| program_name(word))
    };
    (0..words.len())
        .find(|&at| match (runner, by_path(at).as_deref()) {
            (Runner::Ctest, Some("ctest")) => true,
            (Runner::SwiftTest, Some("swift")) => words.get(at + 1) == Some(&"test"),
            (Runner::SwiftTest, Some("swift-test")) => true,
            (Runner::MesonTest, Some("meson")) => words.get(at + 1) == Some(&"test"),
            (Runner::Xcodebuild, Some("xcodebuild")) => words.contains(&"test"),
            _ => false,
        })
        .map(|at| words[at].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_programs_name_is_its_file_without_a_windows_extension() {
        assert_eq!(program_name("cargo"), "cargo");
        assert_eq!(program_name("/usr/bin/go"), "go");
        assert_eq!(program_name("C:\\tools\\gradlew.BAT"), "gradlew");
        assert_eq!(program_name("vitest.Cmd"), "vitest");
        assert_eq!(program_name("ctest.exe"), "ctest");
        assert_eq!(program_name("jest.js"), "jest.js");
        assert_eq!(program_name(".exe"), ".exe");
        assert_eq!(program_name("tox.ini"), "tox.ini");
        // Where the file system ignores case, so does a program's name.
        assert_eq!(program_name_on("C:\\tools\\MVN.CMD", true), "mvn");
        assert_eq!(program_name_on("Gradlew.Bat", true), "gradlew");
        assert_eq!(program_name_on("MVN.CMD", false), "MVN");
    }

    #[test]
    fn a_tool_gets_commands_own_assignments() {
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        let assigned = assignments(&words("env GOARCH=386 GOFLAGS=-tags=x go test ./..."));
        assert_eq!(
            assigned,
            [
                Edit::Set("GOARCH".to_string(), "386".to_string()),
                Edit::Set("GOFLAGS".to_string(), "-tags=x".to_string())
            ]
        );
        assert!(assignments(&words("go test")).is_empty());
        assert!(assignments(&words("env -i A=1 go test")).is_empty());
        let tool = tool("go", Path::new("/r"), &assigned);
        let envs: Vec<(String, Option<String>)> = tool
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&("GOARCH".into(), Some("386".into()))));
        assert!(envs.contains(&(super::super::runner::UNITS_VAR.into(), None)));
        assert_eq!(tool.get_current_dir(), Some(Path::new("/r")));
    }

    // covers: C-32
    #[test]
    fn env_and_the_launchers_are_read_through_and_an_opaque_one_is_not() {
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(without_env(&words("env A=1 B= go test")), words("go test"));
        assert_eq!(
            without_env(&words("/usr/bin/env go test")),
            words("go test")
        );
        assert_eq!(without_env(&words("go test")), words("go test"));
        // \[ADR 0178\] `env -u`, `--unset=`, `--`, and the launchers that only say how they
        // start their program, alone or one before another.
        for (through, program) in [
            ("env -u RUST_BACKTRACE cargo test", "cargo test"),
            ("env -uA --unset=B --unset C -- cargo test", "cargo test"),
            ("env -u A B=1 cargo test", "cargo test"),
            ("env -- go", "go"),
            ("nice -n 10 cargo test", "cargo test"),
            ("nice -5 cargo test", "cargo test"),
            ("nice --adjustment=5 cargo test", "cargo test"),
            ("/usr/bin/time -p cargo test", "cargo test"),
            ("time -o out.txt -f %e go test ./...", "go test ./..."),
            ("timeout 10m cargo test", "cargo test"),
            (
                "timeout -k 5s --signal=TERM --preserve-status 1h pytest",
                "pytest",
            ),
            ("timeout -- 30 pytest -x", "pytest -x"),
            ("nohup cargo test", "cargo test"),
            ("stdbuf -oL -e 0 --input=L pytest", "pytest"),
            ("command cargo test", "cargo test"),
            ("exec -- cargo test", "cargo test"),
            (
                "env -u CI nice -n 5 timeout 600 nohup cargo nextest run",
                "cargo nextest run",
            ),
        ] {
            assert_eq!(without_env(&words(through)), words(program), "{through}");
        }
        // A launcher with no program after it starts none: it is COMMAND's program.
        for kept in ["env A=1", "env", "env -u A", "nice", "timeout 5", "nohup"] {
            assert_eq!(without_env(&words(kept)), words(kept), "{kept}");
            assert!(
                matches!(launch(&words(kept)), Launch::Starts { .. }),
                "{kept}"
            );
        }
        // Opaque: what it does to the program, or to hushrun's variables, can't be told.
        for (opaque, why) in [
            (
                "env -i go test",
                "env -i clears what hushrun gives the test runner",
            ),
            ("env - go test", "env -i clears"),
            ("env --ignore-environment go test", "env -i clears"),
            ("env -S 'cargo test'", "env -S splits"),
            ("env -C sub cargo test", "env -C starts"),
            ("env --chdir=sub cargo test", "env -C starts"),
            ("env -v cargo test", "env's -v"),
            ("env A=1 -u B go test", "a program named -u"),
            ("nice -x cargo test", "nice's -x"),
            ("command -v cargo", "command's -v"),
            ("command -p cargo test", "command's -p"),
            ("exec -c cargo test", "exec's -c"),
            ("env -u A timeout --bogus 5 cargo test", "timeout's --bogus"),
        ] {
            assert_eq!(without_env(&words(opaque)), words(opaque), "{opaque}");
            match launch(&words(opaque)) {
                Launch::Opaque(said) => assert!(said.contains(why), "{opaque}: {said}"),
                other => panic!("{opaque}: {other:?}"),
            }
        }
    }

    // covers: C-32
    #[test]
    fn a_variable_a_launcher_unsets_is_unset_for_every_tool_and_key() {
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        // A variable this process surely has.
        let had = "PATH";
        assert!(std::env::var_os(had).is_some());
        let command = words(&format!(
            "env -u {had} A=1 nice env --unset=B A=2 cargo test"
        ));
        let edits = assignments(&command);
        assert_eq!(
            edits,
            [
                Edit::Unset(had.to_string()),
                Edit::Set("A".into(), "1".into()),
                Edit::Unset("B".into()),
                Edit::Set("A".into(), "2".into()),
            ]
        );
        // Every key that holds a variable reads it as COMMAND's program has it.
        assert_eq!(variable(&edits, had), None);
        assert_eq!(variable(&edits, "A").as_deref(), Some("2"));
        assert_eq!(variable(&edits, "B"), None);
        // Set again after an unset, it is set.
        let again = [Edit::Unset("A".into()), Edit::Set("A".into(), "3".into())];
        assert_eq!(variable(&again, "A").as_deref(), Some("3"));
        // And every tool an adapter starts runs without it.
        let tool = tool("cargo", Path::new("/r"), &edits);
        let envs: Vec<(String, Option<String>)> = tool
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&(had.into(), None)), "{envs:?}");
        assert!(envs.contains(&("A".into(), Some("2".into()))), "{envs:?}");
        assert!(envs.contains(&("B".into(), None)), "{envs:?}");
    }
}
