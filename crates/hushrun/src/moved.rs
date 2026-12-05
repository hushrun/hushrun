//! \[ADR 0188\] A repository that moved (C-179): how the repository id `hushrun.yaml` names, the
//! `origin` remote's and the one the repository's server holds stand to each other. One function,
//! [`standing`], decides it from the three, when it is asked; `hushrun doctor`, `hushrun ready` and
//! `hushrun init` each call it and say what [`Standing`]'s own words say, so no two of them can
//! tell the same repository two stories. Nothing here is stored: a move on the forge or on the
//! server shows the next time anyone asks.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::Path;
use std::time::Duration;

use hushrun_core::policy::{POLICY_FILE, Policy, RepositoryFrom};

use crate::app::{App, Events};
use crate::cli::GlobalOpts;
use crate::exit::Failure;

/// The longest `ready` and `init` wait for the server to say which repository it holds.
const DESCRIBE_BUDGET: Duration = Duration::from_secs(3);

/// How the three ids stand, as [`standing`] decides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Nothing disagrees, or too little is known to tell.
    Agrees,
    /// hushrun.yaml and the origin remote name `new`, and the server holds `old`: the repository
    /// moved, and an owner or admin moves it on the server.
    Moved { old: String, new: String },
    /// The origin remote names `new` and the server holds it, while hushrun.yaml still names
    /// `old`: the server followed the move already; the file's line is what changes.
    Followed { old: String, new: String },
    /// hushrun.yaml names `old` and the origin remote `new`; the server, when `server` says it was
    /// asked, still holds `old`. Renamed or moved on the forge, and the file not edited yet.
    Renamed {
        old: String,
        new: String,
        server: bool,
    },
    /// The origin remote names `held` and the server holds it, while hushrun.yaml names `file`,
    /// another repository than `held` can have moved from: the clone points at a fork or a copy of
    /// the repository the file was written for, and the file's line is what changes.
    Forked { file: String, held: String },
    /// The server holds `held`, which neither hushrun.yaml (`file`) nor the origin remote names.
    Elsewhere { held: String, file: String },
}

/// The ids the clone's remotes name: `origin`'s, and every other remote's, such as a fork's
/// `upstream`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remotes {
    pub origin: Option<String>,
    pub others: Vec<String>,
}

impl Remotes {
    /// The remotes of the clone at `root`, as git's configuration names them; a remote whose URL
    /// names no repository, such as a path, is left out.
    pub fn of(root: &Path) -> Remotes {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["config", "--get-regexp", r"^remote\..*\.url$"])
            .stderr(std::process::Stdio::null())
            .output();
        let text = output
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .unwrap_or_default();
        let mut remotes = Remotes::default();
        for line in text.lines() {
            let Some((key, url)) = line.split_once(' ') else {
                continue;
            };
            let Some(id) = crate::cmd::init::repository_of(url.trim()) else {
                continue;
            };
            if key == "remote.origin.url" {
                remotes.origin = Some(id);
            } else {
                remotes.others.push(id);
            }
        }
        remotes
    }
}

/// Whether two ids can be one repository before and after a move: the same host, and the same
/// owner (a rename) or the same name (a transfer). Ids that share neither are two repositories.
fn related(a: &str, b: &str) -> bool {
    let parts = |id: &str| -> (String, String, String) {
        let id = id.to_ascii_lowercase();
        let mut segments = id.split('/');
        let host = segments.next().unwrap_or_default().to_string();
        let owner = segments.next().unwrap_or_default().to_string();
        let name = id.rsplit('/').next().unwrap_or_default().to_string();
        (host, owner, name)
    };
    let (a, b) = (parts(a), parts(b));
    a.0 == b.0 && (a.1 == b.1 || a.2 == b.2)
}

/// The one function that decides how hushrun.yaml's id (`file`), the clone's remotes' and the
/// id the server holds (`server`, when it said) stand. Ids compare as C-2's do, without regard to
/// case. The origin remote counts only when it can be the same repository as the file's
/// ([`related`]), and an origin that differs from the file is no rename while another remote names
/// the file's id: that is a fork, with the repository as its `upstream`.
pub fn standing(file: &str, remotes: &Remotes, server: Option<&str>) -> Standing {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let origin = remotes.origin.as_deref().filter(|o| !o.trim().is_empty());
    let fork = remotes.others.iter().any(|other| same(other, file));
    let renamed = |origin: &str| !same(origin, file) && related(origin, file) && !fork;
    match (origin, server) {
        (origin, Some(held)) if same(held, file) => match origin {
            Some(origin) if renamed(origin) => Standing::Renamed {
                old: file.to_string(),
                new: origin.to_string(),
                server: true,
            },
            _ => Standing::Agrees,
        },
        (Some(origin), Some(held)) if same(origin, file) && related(held, file) => {
            Standing::Moved {
                old: held.to_string(),
                new: file.to_string(),
            }
        }
        (Some(origin), Some(held)) if same(origin, held) && related(held, file) => {
            Standing::Followed {
                old: file.to_string(),
                new: held.to_string(),
            }
        }
        (Some(origin), Some(held)) if same(origin, held) => Standing::Forked {
            file: file.to_string(),
            held: held.to_string(),
        },
        (_, Some(held)) => Standing::Elsewhere {
            held: held.to_string(),
            file: file.to_string(),
        },
        (Some(origin), None) if renamed(origin) => Standing::Renamed {
            old: file.to_string(),
            new: origin.to_string(),
            server: false,
        },
        _ => Standing::Agrees,
    }
}

impl Standing {
    /// `hushrun doctor`'s `server protocol` line when the server holds another id than the file,
    /// whose words say what to do; [`Self::server_fails`] says whether it is a failure. `None` when
    /// the server holds the file's id.
    pub fn server_line(&self, url: &str) -> Option<String> {
        let hushrun = crate::cmd::ready::hushrun();
        Some(match self {
            Standing::Moved { old, new } => format!(
                "{url} holds {old}, but hushrun.yaml and the origin remote name {new}: it moved. An owner or admin moves it on the server with `{hushrun} repository move {old}`"
            ),
            Standing::Followed { old, new } => format!(
                "{url} holds {new}, as the origin remote names it, but hushrun.yaml says {old}: the server already followed the move, so there is nothing to move there; change `repository: {old}` to `repository: {new}` in hushrun.yaml"
            ),
            Standing::Forked { file, held } => format!(
                "{url} holds {held}, as the origin remote names it, but hushrun.yaml's repository is {file}, another repository: change `repository: {file}` to `repository: {held}` in hushrun.yaml"
            ),
            Standing::Elsewhere { held, file } => format!(
                "{url} holds {held}, but hushrun.yaml's repository is {file}: one URL holds one repository"
            ),
            Standing::Agrees | Standing::Renamed { .. } => return None,
        })
    }

    /// `hushrun doctor`'s `repository` line, a warning, when hushrun.yaml names another id than
    /// the origin remote and the server doesn't hold the remote's either.
    pub fn file_line(&self) -> Option<String> {
        let Standing::Renamed { old, new, server } = self else {
            return None;
        };
        let then = if *server {
            format!(
                "; then an owner or admin moves it on the server with `{} repository move {old}`",
                crate::cmd::ready::hushrun()
            )
        } else {
            String::new()
        };
        Some(format!(
            "hushrun.yaml says {old}, but the origin remote is {new}: it was renamed or moved. Change `repository: {old}` to `repository: {new}` in hushrun.yaml{then}"
        ))
    }

    /// Whether [`Self::server_line`] is a failure. One for a clone that points at what the server
    /// holds, and a hushrun.yaml that names another repository, is a warning: the server and the
    /// clone agree, and the one line to change is in the file.
    pub fn server_fails(&self) -> bool {
        !matches!(self, Standing::Forked { .. })
    }

    /// Whether the server's signers can't be read for hushrun.yaml's id because the server holds
    /// the repository under another: doctor's `signers` line is then a warning that points at the
    /// `server protocol` line, not a second failure.
    pub fn hides_signers(&self) -> bool {
        matches!(
            self,
            Standing::Moved { .. } | Standing::Followed { .. } | Standing::Forked { .. }
        )
    }

    /// The one note `hushrun ready` and `hushrun init` add, when there is something to do.
    pub fn note(&self) -> Option<String> {
        let hushrun = crate::cmd::ready::hushrun();
        match self {
            Standing::Moved { old, new } => Some(format!(
                "The server holds this repository as {old}, but hushrun.yaml and the origin remote name {new}: it moved. An owner or admin moves it on the server with `{hushrun} repository move {old}`; until then its signers can't be read (`{hushrun} doctor` says more)."
            )),
            Standing::Followed { old, new } => Some(format!(
                "hushrun.yaml says {old}, but the origin remote and the server name {new}: the server already followed the move, so change `repository: {old}` to `repository: {new}` in hushrun.yaml."
            )),
            Standing::Forked { file, held } => Some(format!(
                "hushrun.yaml says {file}, but the origin remote and the server name {held}, another repository: change `repository: {file}` to `repository: {held}` in hushrun.yaml."
            )),
            Standing::Renamed { .. } => self.file_line().map(|line| format!("{line}.")),
            Standing::Agrees | Standing::Elsewhere { .. } => None,
        }
    }

    /// The line init offers to change: hushrun.yaml's `old` id becomes `new`, the origin remote's.
    pub fn edit(&self) -> Option<(&str, &str)> {
        match self {
            Standing::Followed { old, new } | Standing::Renamed { old, new, .. } => {
                Some((old.as_str(), new.as_str()))
            }
            Standing::Forked { file, held } => Some((file.as_str(), held.as_str())),
            _ => None,
        }
    }
}

/// How the repository at `root`, whose hushrun.yaml is `policy`, stands now: the origin remote
/// read from git, and the id its server holds asked of it when the file names a server for its
/// events. A server that doesn't answer leaves only the file and the remote to compare.
pub fn here(app: &App<'_>, root: &Path, policy: &Policy) -> Standing {
    // A file that names no repository takes the origin remote's, which can't disagree with it.
    if policy.repository_from != RepositoryFrom::File {
        return Standing::Agrees;
    }
    let remotes = Remotes::of(root);
    let server = match app.events_place(Some(policy)) {
        Events::At(url) => {
            hushrun_ledger::describe(&url, &app.ledger_options_for(&url, Some(DESCRIBE_BUDGET)))
                .ok()
                .and_then(|info| info.repository)
        }
        Events::None | Events::Misconfigured(_) => None,
    };
    standing(&policy.repository, &remotes, server.as_deref())
}

/// How the repository at `root` stands, from the hushrun.yaml in its worktree, the file a person
/// edits; with its text. `None` without a file that parses.
fn here_from_file(global: &GlobalOpts, root: &Path) -> Option<(Standing, String)> {
    let text = std::fs::read_to_string(root.join(POLICY_FILE)).ok()?;
    let policy = crate::context::parse_policy(POLICY_FILE, text.as_bytes(), root).ok()?;
    let app = App::new(global).ok()?;
    Some((here(&app, root, &policy), text))
}

/// \[C-179\] The note `hushrun ready` adds for the repository at `root`, when there is one.
pub fn ready_note(global: &GlobalOpts, root: &Path) -> Option<String> {
    here_from_file(global, root)?.0.note()
}

/// hushrun.yaml's text with its top-level `repository: <old>` line naming `new`, the rest of the
/// line (quotes, a comment) as it was. `None` unless exactly one such line names `old`.
pub fn edit_line(text: &str, old: &str, new: &str) -> Option<String> {
    let mut found = None;
    for (at, line) in text.split_inclusive('\n').enumerate() {
        let Some(rest) = line.strip_prefix("repository:") else {
            continue;
        };
        let value = rest.split(" #").next().unwrap_or(rest).trim();
        let value = value.trim_matches(|c| c == '"' || c == '\'');
        if value.eq_ignore_ascii_case(old) {
            if found.is_some() {
                return None;
            }
            found = Some(at);
        }
    }
    let found = found?;
    let mut edited = String::with_capacity(text.len() + new.len());
    for (at, line) in text.split_inclusive('\n').enumerate() {
        if at != found {
            edited.push_str(line);
            continue;
        }
        let rest = &line["repository:".len()..];
        let start = rest.find(|c: char| !c.is_whitespace()).unwrap_or(0);
        let quoted = rest[start..].starts_with(['"', '\'']);
        let from = start + usize::from(quoted);
        // The value matched `old` but for ASCII case, so it has `old`'s bytes' length.
        edited.push_str("repository:");
        edited.push_str(&rest[..from]);
        edited.push_str(new);
        edited.push_str(&rest[from + old.len()..]);
    }
    Some(edited)
}

/// \[C-179\] What `hushrun init` says and offers before it plans anything else: the note, and for a
/// hushrun.yaml that still names the old id, the edit of that one line: made with `--yes`, asked at
/// a terminal, shown with `--dry-run`, and said as a command to run otherwise. Nothing with a JSON
/// plan, whose notes are init's own.
pub fn in_init(
    global: &GlobalOpts,
    root: &Path,
    yes: bool,
    dry_run: bool,
    json: bool,
) -> Result<(), Failure> {
    if json {
        return Ok(());
    }
    let path = root.join(POLICY_FILE);
    let Some((standing, text)) = here_from_file(global, root) else {
        return Ok(());
    };
    let Some(note) = standing.note() else {
        return Ok(());
    };
    println!("\n{note}");
    let Some((old, new)) = standing.edit() else {
        return Ok(());
    };
    let Some(edited) = edit_line(&text, old, new) else {
        return Ok(());
    };
    let change = format!("change hushrun.yaml's line to `repository: {new}`");
    let agreed = if dry_run {
        println!("init would {change} (--dry-run changes nothing).");
        false
    } else if yes {
        true
    } else if std::io::stdin().is_terminal() {
        print!("Should init {change}? [Y/n] ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        let read = std::io::stdin()
            .lock()
            .read_line(&mut answer)
            .map_err(anyhow::Error::from)?;
        read > 0 && !answer.trim().to_ascii_lowercase().starts_with('n')
    } else {
        println!(
            "Run {} init --yes to {change}, or change it by hand.",
            crate::cmd::ready::hushrun()
        );
        false
    };
    if agreed {
        // Written whole, over the text the edit was made from, read again just before: a file
        // someone changed meanwhile is left as it is.
        match std::fs::read_to_string(&path) {
            Ok(now) if now == text => {
                crate::cmd::setup::write(&path, &edited).map_err(Failure::from)?;
                println!("Changed hushrun.yaml's line to `repository: {new}`: commit it.");
            }
            _ => println!("hushrun.yaml changed meanwhile, so init left it: {change} by hand."),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "github.com/jdoe/shop";
    const NEW: &str = "github.com/acme/shop";

    /// The remotes of a clone whose origin names `origin`, and other remotes `others`.
    fn at(origin: Option<&str>, others: &[&str]) -> Remotes {
        Remotes {
            origin: origin.map(str::to_string),
            others: others.iter().map(|o| o.to_string()).collect(),
        }
    }

    /// How `file`, a clone whose origin names `origin`, and `server` stand.
    fn s(file: &str, origin: Option<&str>, server: Option<&str>) -> Standing {
        standing(file, &at(origin, &[]), server)
    }

    // covers: C-179
    #[test]
    fn one_function_tells_a_move_from_a_rename_and_from_another_repository() {
        // Everything agrees, or nothing more is known.
        assert_eq!(s(NEW, Some(NEW), Some(NEW)), Standing::Agrees);
        assert_eq!(s(NEW, None, None), Standing::Agrees);
        assert_eq!(s(NEW, Some(NEW), None), Standing::Agrees);
        assert_eq!(s(NEW, None, Some(NEW)), Standing::Agrees);
        // Case doesn't count, as C-2's ids compare.
        assert_eq!(
            s(NEW, Some("github.com/Acme/Shop"), Some(NEW)),
            Standing::Agrees
        );
        // The file and the remote agree, the server holds the old id: it moved.
        assert_eq!(
            s(NEW, Some(NEW), Some(OLD)),
            Standing::Moved {
                old: OLD.into(),
                new: NEW.into()
            }
        );
        // A rename keeps the owner, as a transfer keeps the name.
        assert_eq!(
            s(NEW, Some(NEW), Some("github.com/acme/store")),
            Standing::Moved {
                old: "github.com/acme/store".into(),
                new: NEW.into()
            }
        );
        // The remote and the server name the new id, the file the old one: the server followed.
        assert_eq!(
            s(OLD, Some(NEW), Some(NEW)),
            Standing::Followed {
                old: OLD.into(),
                new: NEW.into()
            }
        );
        // Renamed on the forge, and neither the file nor the server followed.
        assert_eq!(
            s(OLD, Some(NEW), Some(OLD)),
            Standing::Renamed {
                old: OLD.into(),
                new: NEW.into(),
                server: true
            }
        );
        assert_eq!(
            s(OLD, Some(NEW), None),
            Standing::Renamed {
                old: OLD.into(),
                new: NEW.into(),
                server: false
            }
        );
        // A fork, whose `upstream` names the file's id, is no rename.
        assert_eq!(
            standing(OLD, &at(Some(NEW), &[OLD]), Some(OLD)),
            Standing::Agrees
        );
        assert_eq!(
            standing(OLD, &at(Some(NEW), &[OLD]), None),
            Standing::Agrees
        );
        // A server that holds what nobody here names, or ids that share no owner, no name or no
        // host, are two repositories: the URL is another's.
        for (file, origin, held) in [
            (NEW, Some(NEW), "github.com/jdoe/other"),
            (NEW, None, OLD),
            (NEW, Some("github.com/jdoe/other"), OLD),
            (NEW, Some(NEW), "gitlab.com/acme/shop"),
        ] {
            assert_eq!(
                s(file, origin, Some(held)),
                Standing::Elsewhere {
                    held: held.into(),
                    file: file.into()
                },
                "{file} {origin:?} {held}"
            );
        }
        assert_eq!(
            s(NEW, Some("github.com/jdoe/other"), None),
            Standing::Agrees
        );
        assert_eq!(s(NEW, Some("gitlab.com/acme/shop"), None), Standing::Agrees);
        // The remote and the server name a repository the file's id can't have moved to, such as
        // a fork set up on its own: the clone and the server agree, and the file's line changes.
        let forked = Standing::Forked {
            file: "github.com/jdoe/other".into(),
            held: NEW.into(),
        };
        assert_eq!(s("github.com/jdoe/other", Some(NEW), Some(NEW)), forked);
        assert_eq!(
            standing(
                "github.com/jdoe/other",
                &at(Some(NEW), &["github.com/jdoe/other"]),
                Some(NEW)
            ),
            forked
        );
        assert!(!forked.server_fails() && forked.hides_signers());
        assert_eq!(forked.edit(), Some(("github.com/jdoe/other", NEW)));
    }

    // covers: C-179
    #[test]
    fn the_remotes_are_read_from_git() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        assert_eq!(Remotes::of(dir.path()), Remotes::default());
        git(&["remote", "add", "origin", "git@github.com:acme/shop.git"]);
        git(&["remote", "add", "upstream", "https://github.com/jdoe/shop"]);
        git(&["remote", "add", "local", "/srv/git/shop.git"]);
        assert_eq!(
            Remotes::of(dir.path()),
            at(Some(NEW), &[OLD]),
            "a path names no repository"
        );
    }

    // covers: C-179
    #[test]
    fn each_standing_says_what_to_do_and_which_line_to_change() {
        let moved = s(NEW, Some(NEW), Some(OLD));
        let line = moved
            .server_line("https://api.hushrun.com/l/acme/shop")
            .unwrap();
        assert!(
            line.ends_with(&format!(
                "it moved. An owner or admin moves it on the server with `hushrun repository move {OLD}`"
            )),
            "{line}"
        );
        assert!(moved.hides_signers());
        assert!(moved.note().unwrap().contains("repository move"));
        assert_eq!(moved.edit(), None);
        let followed = s(OLD, Some(NEW), Some(NEW));
        let line = followed.server_line("u").unwrap();
        assert!(line.contains("already followed the move"), "{line}");
        assert!(
            line.contains(&format!("`repository: {OLD}` to `repository: {NEW}`")),
            "{line}"
        );
        assert!(followed.hides_signers());
        assert_eq!(followed.edit(), Some((OLD, NEW)));
        let renamed = s(OLD, Some(NEW), Some(OLD));
        assert_eq!(renamed.server_line("u"), None);
        assert!(!renamed.hides_signers());
        let line = renamed.file_line().unwrap();
        assert!(line.contains("renamed or moved"), "{line}");
        assert!(line.contains("repository move"), "{line}");
        assert!(
            !s(OLD, Some(NEW), None)
                .file_line()
                .unwrap()
                .contains("repository move")
        );
        let elsewhere = s(NEW, None, Some(OLD));
        assert!(
            elsewhere
                .server_line("u")
                .unwrap()
                .ends_with("one URL holds one repository")
        );
        assert!(!elsewhere.hides_signers());
        assert_eq!(elsewhere.note(), None);
        assert_eq!(Standing::Agrees.note(), None);
        assert_eq!(Standing::Agrees.server_line("u"), None);
    }

    // covers: C-179
    #[test]
    fn init_changes_the_one_repository_line_and_keeps_the_rest() {
        let text = format!(
            "version: 1\nrepository: {OLD}   # the old one\nrepository_url: https://x/l/acme/shop\nchecks:\n  repository: {OLD}\n"
        );
        assert_eq!(
            edit_line(&text, OLD, NEW).unwrap(),
            format!(
                "version: 1\nrepository: {NEW}   # the old one\nrepository_url: https://x/l/acme/shop\nchecks:\n  repository: {OLD}\n"
            )
        );
        assert_eq!(
            edit_line(&format!("repository: \"{OLD}\"\n"), OLD, NEW).unwrap(),
            format!("repository: \"{NEW}\"\n")
        );
        assert_eq!(
            edit_line("repository: github.com/JDoe/shop", OLD, NEW).unwrap(),
            format!("repository: {NEW}")
        );
        // None, two, or another id: nothing to change.
        assert_eq!(edit_line("version: 1\n", OLD, NEW), None);
        assert_eq!(
            edit_line(&format!("repository: {OLD}\nrepository: {OLD}\n"), OLD, NEW),
            None
        );
        assert_eq!(edit_line(&format!("repository: {NEW}\n"), OLD, NEW), None);
    }
}
