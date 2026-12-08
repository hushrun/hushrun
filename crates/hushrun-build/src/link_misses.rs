//! \[ADR 0209\] Why linked outputs the baked store holds compiled here, said once per run (B-64).
//!
//! A linked output's second key holds its link environment, E (B-37), so a machine whose C
//! driver, linker, start files or C runtime differ from the baking machine's finds another key
//! for every build script, proc macro and program, and compiles them. The store's own E can't be
//! read on that miss: its block's description, which holds E's list, is in its pack, sealed with
//! the block's own key (B-27), which is the key this machine didn't compute. What the run may
//! read is each row's digest of E (B-63) in the run's index of the rows it may open, and its own
//! E, which the lookup computed from the hint's question.
//!
//! So the wrapper, for a linked compile whose hints gave second keys and found no block, in a run
//! that reads a baked store, notes the E it computed ([`note()`]): one line per compile in the
//! session's folder, and E's list once per digest. The run's end ([`line()`]) counts, by class,
//! the compiles whose E is none of the store's rows of that class, and says them in one line
//! with what links here, so a person can lay it beside the baking machine's. Nothing here is
//! read on a lookup's path or decides a key, a reuse, or what is stored or sent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::Path;

use hushrun_core::blocks::Hex32;
use serde::{Deserialize, Serialize};

use crate::linkenv::{Item, LinkEnv};
use crate::model::Class;

/// The session's folder of what this module keeps: [`LOG`], and one E's list per digest.
const FOLDER: &str = "link-misses";

/// One line per linked compile noted, appended whole.
const LOG: &str = "misses.jsonl";

/// How many libraries the driver loads are named.
const MOST_LOADS: usize = 2;

/// One linked compile whose lookup found no block.
#[derive(Debug, Serialize, Deserialize)]
struct Miss {
    class: Class,
    /// The digest of each E the lookup computed, as a baked store's row holds it
    /// ([`crate::baked::row_link_environment`]): one for each distinct hint's question.
    environments: Vec<Hex32>,
}

/// Notes a linked compile (`class`) of the run whose session folder is `session`, whose hints
/// gave second keys under these link environments and found no block, here or in the baked
/// store. A library links nothing and is never noted, nor is an E that is unknown. Never fails
/// the compile: a note that can't be written is left out.
pub fn note<'a>(session: &Path, class: Class, environments: impl IntoIterator<Item = &'a LinkEnv>) {
    if class == Class::Library {
        return;
    }
    let folder = session.join(FOLDER);
    let mut digests = Vec::new();
    for env in environments {
        if env.digest().is_none() {
            continue;
        }
        let Some(digest) = serde_json::to_value(env)
            .ok()
            .and_then(|value| crate::baked::row_link_environment(&value))
        else {
            continue;
        };
        if digests.contains(&digest) {
            continue;
        }
        digests.push(digest);
        keep_list(&folder, &digest, env);
    }
    if digests.is_empty() {
        return;
    }
    let Ok(mut line) = serde_json::to_vec(&Miss {
        class,
        environments: digests,
    }) else {
        return;
    };
    line.push(b'\n');
    // One write of one whole line, to a file opened for appending, as the run's log is.
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(LOG))
    {
        let _ = file.write_all(&line);
    }
}

/// E's list under its digest, written once for the run: whole, under a temporary name, then
/// linked in place where no other compile put it first.
fn keep_list(folder: &Path, digest: &Hex32, env: &LinkEnv) {
    let path = folder.join(format!("{digest}.json"));
    if path.exists() {
        return;
    }
    let Ok(text) = serde_json::to_vec(env) else {
        return;
    };
    if fs::create_dir_all(folder).is_err() {
        return;
    }
    let temp = folder.join(format!(".{}.tmp", crate::baked::unique("link-environment")));
    if fs::write(&temp, text).is_ok() {
        // The first compile's list stays: a link names no file already there.
        let _ = fs::hard_link(&temp, &path);
    }
    let _ = fs::remove_file(&temp);
}

/// The run's one line, after COMMAND: how many linked compiles of each class, noted by [`note()`],
/// have an E that none of the baked store's rows of that class holds (the rows the run may open,
/// in its index in `session`), with what links here. `None` when there are none, when the run
/// reads no baked store, or when the store holds no row of the class with an E (a store baked
/// from a backend, whose rows don't carry it).
pub fn line(session: &Path) -> Option<String> {
    let text = fs::read_to_string(session.join(FOLDER).join(LOG)).ok()?;
    let mut theirs: HashMap<&'static str, HashSet<Hex32>> = HashMap::new();
    for row in crate::baked::index_rows(&session.join(crate::baked::INDEX)) {
        if let Some(env) = row.link_environment {
            theirs.entry(row.class.word()).or_default().insert(env);
        }
    }
    let mut counts: BTreeMap<u8, u64> = BTreeMap::new();
    let mut tally: Vec<(Hex32, u64)> = Vec::new();
    for miss in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Miss>(l).ok())
    {
        let Some(store) = theirs.get(miss.class.as_str()) else {
            continue;
        };
        if miss.environments.iter().any(|env| store.contains(env)) {
            continue;
        }
        let Some(first) = miss.environments.first() else {
            continue;
        };
        *counts.entry(order(miss.class)).or_default() += 1;
        match tally.iter_mut().find(|(env, _)| env == first) {
            Some((_, n)) => *n += 1,
            None => tally.push((*first, 1)),
        }
    }
    if counts.is_empty() {
        return None;
    }
    let what: Vec<String> = counts.iter().map(|(class, n)| plural(*class, *n)).collect();
    let mut line = format!(
        "build: {} compiled here: the baked store's were all linked in another link environment \
         (C driver, linker, start files, C runtime) than this machine's",
        and(&what)
    );
    // The E most of them had, the first noted of those that tie: its list, as the first
    // compile with it kept it.
    if let Some((most, _)) = tally.iter().rev().max_by_key(|(_, n)| *n)
        && let Some(here) = fs::read(session.join(FOLDER).join(format!("{most}.json")))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<LinkEnv>(&bytes).ok())
            .and_then(|env| match env {
                LinkEnv::Known { items, .. } => here(&items),
                LinkEnv::Unknown { .. } => None,
            })
    {
        line.push_str(&format!(", where {here}"));
    }
    Some(line)
}

/// What links here, from E's list, for a person to lay beside the baking machine's: the driver
/// as rustc named it and the first libraries it loads that aren't the C library's (a clang loads
/// its own), the program its dry run names (`collect2`, or the `ld`), and the folders of the start
/// files (gcc's own, by its version). `None` without a driver.
fn here(items: &[Item]) -> Option<String> {
    let at = items.iter().position(|item| item.role == "driver")?;
    let mut text = items[at].name.clone();
    let loads: Vec<&str> = items[at + 1..]
        .iter()
        .take_while(|item| item.role == "loads" || item.role == "interpreter")
        .filter(|item| item.role == "loads" && item.by.is_none())
        .map(|item| item.name.as_str())
        .collect();
    let program = items.iter().find(|item| item.role == "program");
    if !loads.is_empty() {
        text.push_str(" loads ");
        text.push_str(&loads[..loads.len().min(MOST_LOADS)].join(", "));
        if loads.len() > MOST_LOADS {
            text.push_str(", …");
        }
        if program.is_some() {
            text.push_str(" and");
        }
    }
    if let Some(program) = program {
        text.push_str(" runs ");
        text.push_str(&program.name);
    }
    let mut starts: Vec<&str> = Vec::new();
    for item in items.iter().filter(|item| item.role == "file") {
        if let Some((dir, file)) = item.name.rsplit_once('/')
            && file.ends_with(".o")
            && !starts.contains(&dir)
        {
            starts.push(dir);
        }
    }
    if !starts.is_empty() {
        let starts: Vec<String> = starts.iter().map(|dir| (*dir).to_string()).collect();
        text.push_str(&format!(", with start files in {}", and(&starts)));
    }
    Some(text)
}

/// The order classes are said in.
fn order(class: Class) -> u8 {
    match class {
        Class::BuildScript => 0,
        Class::ProcMacro => 1,
        Class::Program => 2,
        Class::Library => 3,
    }
}

/// `1 build script`, `12 proc macros`.
fn plural(order: u8, n: u64) -> String {
    let (one, many) = match order {
        0 => ("build script", "build scripts"),
        1 => ("proc macro", "proc macros"),
        2 => ("program", "programs"),
        _ => ("library", "libraries"),
    };
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `a`, `a and b`, `a, b and c`.
fn and(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushrun_core::Digest;

    fn item(role: &str, name: &str, by: Option<&str>) -> Item {
        Item {
            role: role.into(),
            name: name.into(),
            sha256: Digest::of(name.as_bytes()),
            by: by.map(str::to_string),
        }
    }

    // covers: B-64
    #[test]
    fn what_links_here_names_the_driver_its_own_libraries_the_program_and_the_start_files() {
        // A clang that links with gcc 14's start files, as a sandbox's `cc` may.
        let clang = [
            item("dry-run", "cc", None),
            item("driver", "cc", None),
            item(
                "interpreter",
                "/lib64/ld-linux-x86-64.so.2",
                Some("glibc-interface"),
            ),
            item("loads", "libclang-cpp.so.18.1", None),
            item("loads", "libLLVM.so.18.1", None),
            item("loads", "libstdc++.so.6", None),
            item("loads", "libc.so.6", Some("glibc-interface")),
            item("program", "/usr/bin/ld", None),
            item("file", "/usr/lib/x86_64-linux-gnu/Scrt1.o", None),
            item("file", "/usr/lib/x86_64-linux-gnu/crti.o", None),
            item("file", "/usr/lib/gcc/x86_64-linux-gnu/14/crtbeginS.o", None),
            item("library", "-lc", None),
        ];
        assert_eq!(
            here(&clang).unwrap(),
            "cc loads libclang-cpp.so.18.1, libLLVM.so.18.1, … and runs /usr/bin/ld, with \
             start files in /usr/lib/x86_64-linux-gnu and /usr/lib/gcc/x86_64-linux-gnu/14"
        );
        // gcc's driver loads the C library alone.
        let gcc = [
            item("driver", "cc", None),
            item("loads", "libc.so.6", Some("glibc-interface")),
            item(
                "program",
                "/usr/libexec/gcc/x86_64-linux-gnu/13/collect2",
                None,
            ),
            item("file", "/usr/lib/gcc/x86_64-linux-gnu/13/crtbeginS.o", None),
            item(
                "file",
                "/usr/libexec/gcc/x86_64-linux-gnu/13/lto-wrapper",
                None,
            ),
        ];
        assert_eq!(
            here(&gcc).unwrap(),
            "cc runs /usr/libexec/gcc/x86_64-linux-gnu/13/collect2, with start files in \
             /usr/lib/gcc/x86_64-linux-gnu/13"
        );
        assert_eq!(here(&gcc[1..]), None, "no driver");
    }
}
