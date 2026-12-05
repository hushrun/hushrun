//! \[ADR 0200\] B-161: `cargo clippy`'s driver under one name on every machine.
//!
//! Cargo hashes `RUSTC_WORKSPACE_WRAPPER`'s path, as text, into a workspace member's `-C metadata`
//! and `-C extra-filename` (cargo 0.95 and 0.101, `compute_metadata` in
//! `build_runner/compilation_files.rs`), and `cargo-clippy` sets that variable to the
//! `clippy-driver` beside its own executable (`ClippyCmd::path`, from `env::current_exe()`). So
//! each member's clippy compile names the folder the toolchain lies in, and a machine whose
//! toolchain lies elsewhere computes other keys for all of them, with the same toolchain.
//!
//! A run puts a program named `cargo-clippy` first on COMMAND's `PATH` (the hushrun crate's
//! programs on `PATH`, ADR 0080), which [`step`] tells what to start:
//!
//! 1. Started by cargo (`cargo-clippy clippy …`), the real `cargo-clippy`, with `CARGO` naming this
//!    program and [`CARGO_VAR`] the cargo that started it.
//! 2. Started by the real `cargo-clippy` as its cargo (`check …`, `fix …`), that cargo, with
//!    `RUSTC_WORKSPACE_WRAPPER` replaced by [`stable_driver`]'s link to the same driver:
//!    `/tmp/hushrun-clippy-<the driver's SHA-256>/clippy-driver`, the same text wherever the
//!    toolchain lies, and another for another driver.
//!
//! The driver that runs is the one `cargo-clippy` named, through a link; cargo, `cargo-clippy` and
//! their arguments are as they were. Any doubt (no driver, a folder that isn't this user's alone,
//! a link that can't be made) leaves the variable as `cargo-clippy` set it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use hushrun_core::Digest;

/// The program's name, which cargo looks for on `PATH` for `cargo clippy`.
pub const PROGRAM: &str = "cargo-clippy";
/// The variable that holds, for the program started as the real `cargo-clippy`'s cargo, the cargo
/// that started `cargo-clippy`. Set only in the real `cargo-clippy`'s environment.
pub const CARGO_VAR: &str = "HUSHRUN_CLIPPY_CARGO";
/// The variable cargo reads the workspace members' wrapper from, which `cargo-clippy` sets.
pub const WORKSPACE_WRAPPER: &str = "RUSTC_WORKSPACE_WRAPPER";
/// The folder the stable links are made in: the same text on every Unix machine.
pub const PLACE: &str = "/tmp";
/// The start of a stable link's folder's name, before the driver's digest.
pub const PREFIX: &str = "hushrun-clippy-";
/// The driver's file name, which the link keeps: cargo and hushrun know clippy by it.
pub const DRIVER: &str = "clippy-driver";

/// What the program named [`PROGRAM`] starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Started by cargo: the real `cargo-clippy`, which the caller finds on `PATH` as COMMAND had
    /// it, with these variables set.
    Clippy { set: Vec<(OsString, OsString)> },
    /// Started by the real `cargo-clippy` as its cargo: `cargo`, with these variables set and
    /// those removed.
    Cargo {
        cargo: OsString,
        set: Vec<(OsString, OsString)>,
        remove: Vec<OsString>,
    },
}

/// What to start, from the process's variables `env`: `programs` is the folder of programs on
/// `PATH` this one is in, when known, and `memo_dir` where the driver's digest is kept (the
/// store's compiler memos, which B-161 shares).
pub fn step(
    env: &dyn Fn(&str) -> Option<OsString>,
    programs: Option<&Path>,
    memo_dir: Option<&Path>,
) -> Step {
    step_in(env, programs, Path::new(PLACE), memo_dir)
}

/// [`step`], with the stable links made in `place`.
pub fn step_in(
    env: &dyn Fn(&str) -> Option<OsString>,
    programs: Option<&Path>,
    place: &Path,
    memo_dir: Option<&Path>,
) -> Step {
    if let Some(cargo) = env(CARGO_VAR).filter(|value| !value.is_empty()) {
        let mut set = Vec::new();
        let mut remove = vec![OsString::from(CARGO_VAR)];
        // `CARGO` as cargo set it for `cargo-clippy`; cargo itself reads its own path.
        if Path::new(&cargo).is_absolute() {
            set.push((OsString::from("CARGO"), cargo.clone()));
        } else {
            remove.push(OsString::from("CARGO"));
        }
        if let Some(driver) = env(WORKSPACE_WRAPPER)
            && let Some(link) = stable_driver_in(Path::new(&driver), place, memo_dir)
        {
            set.push((OsString::from(WORKSPACE_WRAPPER), link.into_os_string()));
        }
        return Step::Cargo { cargo, set, remove };
    }
    let mut set = Vec::new();
    if let Some(programs) = programs {
        // `cargo-clippy` starts `$CARGO`, else `cargo` on `PATH`; this program starts that one.
        let cargo = env("CARGO")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| OsString::from("cargo"));
        set.push((
            OsString::from("CARGO"),
            programs.join(PROGRAM).into_os_string(),
        ));
        set.push((OsString::from(CARGO_VAR), cargo));
    }
    Step::Clippy { set }
}

/// The link to the driver at `driver` that cargo is given in its place: `/tmp/hushrun-clippy-<the
/// first 32 hexadecimal digits of the driver's SHA-256>/clippy-driver`, pointing at the driver's
/// resolved path, made or replaced whole. `None`, and the driver keeps its own path, when it isn't
/// a `clippy-driver`, can't be read, or the folder is anything but a folder of this user's that no
/// one else can write to.
pub fn stable_driver(driver: &Path, memo_dir: Option<&Path>) -> Option<PathBuf> {
    stable_driver_in(driver, Path::new(PLACE), memo_dir)
}

/// [`stable_driver`], in `place`.
pub fn stable_driver_in(driver: &Path, place: &Path, memo_dir: Option<&Path>) -> Option<PathBuf> {
    if driver.file_name() != Some(OsStr::new(DRIVER)) {
        return None;
    }
    let resolved = std::fs::canonicalize(driver).ok()?;
    if !std::fs::metadata(&resolved).ok()?.is_file() {
        return None;
    }
    let content = crate::compiler::driver_sha256(&resolved, memo_dir).ok()?;
    let folder = place.join(folder_name(&content));
    let link = folder.join(DRIVER);
    own_folder(&folder)?;
    if std::fs::read_link(&link).is_ok_and(|target| target == resolved) {
        return Some(link);
    }
    let temp = folder.join(crate::baked::unique(&format!(".{DRIVER}.tmp")));
    symlink(&resolved, &temp).ok()?;
    if std::fs::rename(&temp, &link).is_err() {
        let _ = std::fs::remove_file(&temp);
        return None;
    }
    Some(link)
}

/// The name of the folder of the link to a driver whose bytes' SHA-256 is `content`.
pub fn folder_name(content: &Digest) -> String {
    format!("{PREFIX}{}", &content.hex()[..32])
}

/// Makes `folder`, this user's alone, or checks that it is: a folder, not a link, owned by this
/// user, which neither its group nor others can write to. Then no one else can change the link in
/// it between its check and the driver's start.
#[cfg(unix)]
fn own_folder(folder: &Path) -> Option<()> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    let made = std::fs::DirBuilder::new().mode(0o700).create(folder);
    if let Err(err) = made
        && err.kind() != std::io::ErrorKind::AlreadyExists
    {
        return None;
    }
    let meta = std::fs::symlink_metadata(folder).ok()?;
    let ours = meta.uid() == rustix::process::geteuid().as_raw();
    (meta.file_type().is_dir() && ours && meta.mode() & 0o022 == 0).then_some(())
}

#[cfg(not(unix))]
fn own_folder(_folder: &Path) -> Option<()> {
    None
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("no links on this platform"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt as _;

    fn driver_at(dir: &Path, bytes: &[u8]) -> PathBuf {
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let driver = bin.join(DRIVER);
        std::fs::write(&driver, bytes).unwrap();
        std::fs::set_permissions(&driver, std::fs::Permissions::from_mode(0o755)).unwrap();
        driver
    }

    fn vars(pairs: &[(&str, &OsStr)]) -> HashMap<String, OsString> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), value.to_os_string()))
            .collect()
    }

    // covers: B-161
    #[test]
    fn the_same_driver_at_two_places_gets_one_link() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("tmp");
        std::fs::create_dir(&place).unwrap();
        let one = driver_at(
            &dir.path().join("home/runner/.rustup/toolchains/x"),
            b"driver 1",
        );
        let two = driver_at(
            &dir.path().join("usr/local/rustup/toolchains/x"),
            b"driver 1",
        );
        let other = driver_at(&dir.path().join("opt/rustup/toolchains/y"), b"driver 2");

        let a = stable_driver_in(&one, &place, None).unwrap();
        assert!(a.starts_with(&place), "{}", a.display());
        assert_eq!(a.file_name(), Some(OsStr::new(DRIVER)));
        assert_eq!(std::fs::read_link(&a).unwrap(), one.canonicalize().unwrap());
        // The other place: the same text, now pointing at the driver this run was given.
        let b = stable_driver_in(&two, &place, None).unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read_link(&b).unwrap(), two.canonicalize().unwrap());
        // Another driver: another link.
        let c = stable_driver_in(&other, &place, None).unwrap();
        assert_ne!(a, c);
        assert_eq!(std::fs::read(&c).unwrap(), b"driver 2");
        assert_eq!(std::fs::read(&b).unwrap(), b"driver 1");
        let mode = std::fs::metadata(a.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    // covers: B-161
    #[test]
    fn a_folder_someone_else_could_change_or_no_driver_leaves_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("tmp");
        std::fs::create_dir(&place).unwrap();
        let driver = driver_at(&dir.path().join("t"), b"driver 1");
        // Not a clippy-driver, or none there.
        let rustc = dir.path().join("t/bin/rustc");
        std::fs::write(&rustc, b"rustc").unwrap();
        assert_eq!(stable_driver_in(&rustc, &place, None), None);
        assert_eq!(
            stable_driver_in(&dir.path().join("gone/clippy-driver"), &place, None),
            None
        );
        // A folder others can write to, or a link where the folder goes, is passed over.
        let content = crate::compiler::driver_sha256(&driver, None).unwrap();
        let folder = place.join(folder_name(&content));
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(stable_driver_in(&driver, &place, None), None);
        std::fs::remove_dir(&folder).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
        assert_eq!(stable_driver_in(&driver, &place, None), None);
        assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
    }

    // covers: B-161
    #[test]
    fn started_by_cargo_it_starts_clippy_and_as_its_cargo_the_cargo_with_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("tmp");
        std::fs::create_dir(&place).unwrap();
        let programs = dir.path().join("run/programs");
        let driver = driver_at(&dir.path().join("rustup/toolchains/x"), b"driver 1");
        let cargo = dir.path().join("rustup/toolchains/x/bin/cargo");

        // Started by cargo.
        let env = vars(&[("CARGO", cargo.as_os_str())]);
        let first = step_in(&|n| env.get(n).cloned(), Some(&programs), &place, None);
        let Step::Clippy { set } = &first else {
            panic!("{first:?}")
        };
        let set: HashMap<_, _> = set.iter().cloned().collect();
        assert_eq!(
            set[OsStr::new("CARGO")],
            programs.join(PROGRAM).into_os_string()
        );
        assert_eq!(set[OsStr::new(CARGO_VAR)], cargo.clone().into_os_string());

        // Started by the real cargo-clippy as its cargo.
        let env = vars(&[
            ("CARGO", programs.join(PROGRAM).as_os_str()),
            (CARGO_VAR, cargo.as_os_str()),
            (WORKSPACE_WRAPPER, driver.as_os_str()),
        ]);
        let second = step_in(&|n| env.get(n).cloned(), Some(&programs), &place, None);
        let Step::Cargo {
            cargo: started,
            set,
            remove,
        } = &second
        else {
            panic!("{second:?}")
        };
        assert_eq!(started, cargo.as_os_str());
        assert_eq!(remove, &[OsString::from(CARGO_VAR)]);
        let set: HashMap<_, _> = set.iter().cloned().collect();
        assert_eq!(set[OsStr::new("CARGO")], cargo.clone().into_os_string());
        let link = PathBuf::from(&set[OsStr::new(WORKSPACE_WRAPPER)]);
        assert!(link.starts_with(&place), "{}", link.display());
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            driver.canonicalize().unwrap()
        );

        // A wrapper that isn't clippy's driver stays; a bare cargo is found on PATH.
        let env = vars(&[
            (CARGO_VAR, OsStr::new("cargo")),
            (WORKSPACE_WRAPPER, OsStr::new("/x/other")),
        ]);
        assert_eq!(
            step_in(&|n| env.get(n).cloned(), Some(&programs), &place, None),
            Step::Cargo {
                cargo: "cargo".into(),
                set: Vec::new(),
                remove: vec![CARGO_VAR.into(), "CARGO".into()],
            }
        );
        // No folder of programs known: the real cargo-clippy as it is.
        assert_eq!(
            step_in(&|_| None, None, &place, None),
            Step::Clippy { set: Vec::new() }
        );
    }
}
