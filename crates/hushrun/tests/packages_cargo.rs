//! `hushrun packages` with Cargo (K-6, K-10): a store harvested from a cargo home is seeded into
//! an empty one by `hushrun run` before COMMAND, each `.crate` only when its SHA-256 is the
//! checksum `Cargo.lock` pins, and an offline build passes. The fixture depends on a crate
//! hushrun itself locks, so the machine's cargo home holds it once hushrun is built; where it
//! doesn't, the test says so and passes.

#[path = "common/cli.rs"]
mod cli;
#[path = "common/repo.rs"]
mod repo;
#[path = "common/store.rs"]
mod store;

use std::path::{Path, PathBuf};

use cli::Cli as _;
use repo::Repo;

/// The crate the fixture depends on, as hushrun's own `Cargo.lock` pins it.
const CRATE: &str = "itoa";

/// The version and checksum hushrun's `Cargo.lock` gives [`CRATE`].
fn pinned() -> (String, String) {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let text = std::fs::read_to_string(lock).unwrap();
    let at = text
        .find(&format!("name = \"{CRATE}\"\n"))
        .expect("hushrun locks the crate");
    let field = |name: &str| {
        let rest = &text[at..];
        let start = rest.find(&format!("{name} = \"")).unwrap() + name.len() + 4;
        rest[start..start + rest[start..].find('"').unwrap()].to_string()
    };
    (field("version"), field("checksum"))
}

/// This machine's cargo home, as the test process has it.
fn machine_cargo_home() -> PathBuf {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cargo"))
}

/// The registry folder of the machine's cargo home that holds `file`, if one does.
fn registry_holding(file: &str) -> Option<String> {
    std::fs::read_dir(machine_cargo_home().join("registry/cache"))
        .ok()?
        .flatten()
        .find(|e| e.path().join(file).is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// A cargo home with only the index entries of [`CRATE`], copied from the machine's: what
/// `cargo build --offline` needs besides the crate itself. The crate is the store's to give.
fn empty_cargo_home(at: &Path, registry: &str) {
    let from = machine_cargo_home().join("registry/index").join(registry);
    let to = at.join("registry/index").join(registry);
    let entry = format!(".cache/{}/{}/{CRATE}", &CRATE[..2], &CRATE[2..4]);
    for file in ["config.json", entry.as_str()] {
        let dest = to.join(file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(from.join(file), dest).unwrap();
    }
}

/// What two runs' key logs (`HUSHRUN_BUILD_KEY_LOG`) say of each crate, for a failure to show:
/// each run's outcome, whether its lookup found a block, the run's audit, and every part of the
/// keys whose digest differs between them. A block found under the same keys and built anyway
/// was audited; a part that differs is what made the lookup miss.
fn key_differences(before: &Path, after: &Path) -> String {
    use serde_json::Value;
    use std::collections::BTreeMap;
    let crates = |log: &Path| -> BTreeMap<String, Value> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|line| Some((line["crate_name"].as_str()?.to_string(), line)))
            .collect()
    };
    fn flat(value: &Value, at: String, out: &mut BTreeMap<String, String>) {
        match value {
            Value::Object(members) => {
                for (name, value) in members {
                    flat(value, format!("{at}/{name}"), out);
                }
            }
            Value::Array(items) => {
                for (n, value) in items.iter().enumerate() {
                    flat(value, format!("{at}/{n}"), out);
                }
            }
            leaf => {
                out.insert(at, leaf.to_string());
            }
        }
    }
    let (before, after) = (crates(before), crates(after));
    let mut said = format!(
        "key logs: {} crates before, {} after\n",
        before.len(),
        after.len()
    );
    let names: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for name in names {
        let (b, a) = (&before.get(name), &after.get(name));
        let state = |line: &Option<&Value>| match line {
            Some(line) => format!(
                "{} found={} audit={}",
                line["outcome"], line["found"], line["audit"]
            ),
            None => "absent".to_string(),
        };
        said.push_str(&format!(
            "{name}: before {}, after {}\n",
            state(b),
            state(a)
        ));
        let (mut fb, mut fa) = (BTreeMap::new(), BTreeMap::new());
        for (line, out) in [(b, &mut fb), (a, &mut fa)] {
            if let Some(line) = line {
                for part in [
                    "step",
                    "first",
                    "first_parts",
                    "compiler",
                    "block",
                    "second_parts",
                ] {
                    flat(&line["keys"][part], part.to_string(), out);
                }
            }
        }
        let paths: std::collections::BTreeSet<&String> = fb.keys().chain(fa.keys()).collect();
        let differ: Vec<String> = paths
            .into_iter()
            .filter(|path| fb.get(*path) != fa.get(*path))
            .map(|path| format!("  {path}: {:?} -> {:?}", fb.get(path), fa.get(path)))
            .collect();
        if differ.is_empty() {
            said.push_str("  the same keys\n");
        }
        for line in differ.iter().take(40) {
            said.push_str(line);
            said.push('\n');
        }
    }
    said
}

// covers: K-6, K-10
#[test]
fn a_store_seeds_an_empty_cargo_home_with_the_crates_cargo_lock_pins() {
    let (version, checksum) = pinned();
    let file = format!("{CRATE}-{version}.crate");
    let Some(registry) = registry_holding(&file) else {
        eprintln!("note: skipping: this machine's cargo home doesn't hold {file}");
        return;
    };
    // The test's HOME is its own; rustup still finds this machine's toolchains.
    let rustup = std::env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".rustup"));
    let r = Repo::new(&[
        (".gitignore".into(), "target/\n".into()),
        (
            "Cargo.toml".into(),
            format!("[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{CRATE} = \"={version}\"\n"),
        ),
        (
            "Cargo.lock".into(),
            format!("version = 4\n\n[[package]]\nname = \"{CRATE}\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"{checksum}\"\n\n[[package]]\nname = \"shop\"\nversion = \"0.1.0\"\ndependencies = [\n \"{CRATE}\",\n]\n"),
        ),
        (
            "src/lib.rs".into(),
            "pub fn show(n: u32) -> String { itoa::Buffer::new().format(n).to_string() }\n".into(),
        ),
    ])
    .clear(&["CARGO_HOME", "CARGO_TARGET_DIR", "HUSHRUN_PACKAGES_LOWER", "HUSHRUN_PACKAGES"])
    .give("RUSTUP_HOME", rustup);
    // A harvest from a cargo home that holds the crate and a file of cargo's own.
    let filled = r.root.join("filled");
    let crates = filled.join("registry/cache").join(&registry);
    std::fs::create_dir_all(&crates).unwrap();
    std::fs::copy(
        machine_cargo_home()
            .join("registry/cache")
            .join(&registry)
            .join(&file),
        crates.join(&file),
    )
    .unwrap();
    std::fs::write(
        filled
            .join("registry/cache")
            .join(&registry)
            .join(".package-cache"),
        "",
    )
    .unwrap();
    let store = r.root.join("packages");
    let baked = r
        .hushrun()
        .args(["packages", "bake", "--no-sign", "--out"])
        .arg(&store)
        .arg("--harvest")
        .arg(format!("cargo={}", filled.display()))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&baked.stdout).into_owned();
    assert!(
        baked.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&baked.stderr)
    );
    assert!(said.contains("packages: cargo: 1 files"), "{said}");
    assert!(said.contains("(Cargo.lock, Cargo.toml)"), "{said}");
    assert!(
        said.contains("the store is unsigned (--no-sign): each part is checked against its lockfile, so any run reads it"),
        "{said}"
    );
    // The row names the package and Cargo.lock's checksum.
    let rows = std::fs::read_to_string(store.join("rows/cargo.jsonl")).unwrap();
    assert!(
        rows.contains(&format!("\"package\":\"{CRATE}@{version}\"")),
        "{rows}"
    );
    assert!(
        rows.contains(&format!("\"locked\":\"{checksum}\"")),
        "{rows}"
    );
    let packages = std::fs::read_to_string(store.join("packages.json")).unwrap();
    assert!(
        packages.contains("\"verified_by\": \"lockfile\""),
        "{packages}"
    );

    let home = r.root.join("cargo-home");
    let run = |name: &str, store: &Path| {
        let mut cmd = r.hushrun();
        cmd.args(["run", name, "--", "cargo", "build", "--offline", "--locked"])
            .env("CARGO_HOME", &home)
            .env("HUSHRUN_PACKAGES_LOWER", store);
        cmd.output().unwrap()
    };
    empty_cargo_home(&home, &registry);
    let first = run("b", &store);
    let err = String::from_utf8_lossy(&first.stderr).into_owned();
    assert!(first.status.success(), "{err}");
    assert!(
        err.contains("packages: cargo: seeded 1 files into "),
        "{err}"
    );
    let seeded = home.join("registry/cache").join(&registry).join(&file);
    assert_eq!(
        hushrun_core::blocks::Hex32::sha256(&std::fs::read(&seeded).unwrap()).to_string(),
        checksum
    );
    // covers: K-10
    // The check's key is the same with and without the store: the run without it skips.
    let second = run("b", Path::new(""));
    let err = String::from_utf8_lossy(&second.stderr).into_owned();
    assert!(err.contains("b skipped"), "{err}");

    // covers: K-10
    // Nor does a block's: the crate a seed gave compiles to the blocks the same crate downloaded
    // does, with build reuse on. The audit is off (B-16): left on, it compiles one reuse in
    // fifty anyway, picked by the key and the run's start, and the summary counts that crate
    // as built. Each run's keys go to a log of its own, which a failure prints.
    let keyed = |name: &str, store: &Path, home: &Path| {
        let mut cmd = r.hushrun();
        cmd.args(["run", name, "--", "cargo", "build", "--offline", "--locked"])
            .env("HUSHRUN_BUILD", "on")
            .env("HUSHRUN_BUILD_AUDIT", "none")
            .env(
                "HUSHRUN_BUILD_KEY_LOG",
                r.root.join(format!("keys-{name}.jsonl")),
            )
            .env("CARGO_HOME", home)
            .env("HUSHRUN_PACKAGES_LOWER", store);
        String::from_utf8_lossy(&cmd.output().unwrap().stderr).into_owned()
    };
    let other = r.root.join("cargo-home-2");
    let _ = std::fs::remove_dir_all(r.repo.join("target"));
    empty_cargo_home(&other, &registry);
    let err = keyed("k1", &store, &other);
    assert!(err.contains("build: 2 crates built, none reused"), "{err}");
    let _ = std::fs::remove_dir_all(r.repo.join("target"));
    let _ = std::fs::remove_dir_all(&other);
    empty_cargo_home(&other, &registry);
    let downloaded = other.join("registry/cache").join(&registry);
    std::fs::create_dir_all(&downloaded).unwrap();
    std::fs::copy(crates.join(&file), downloaded.join(&file)).unwrap();
    let err = keyed("k2", Path::new(""), &other);
    assert!(
        err.contains("build: 2 of 2 crates reused"),
        "{err}\n{}",
        key_differences(&r.root.join("keys-k1.jsonl"), &r.root.join("keys-k2.jsonl"))
    );

    // Without the store the same offline build fails: the store is what it read.
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(r.repo.join("target"));
    empty_cargo_home(&home, &registry);
    assert!(!run("c", Path::new("")).status.success());

    // A crate changed in place, the same size: never copied, and the build doesn't get it.
    let part = store
        .join("parts/cargo/registry/cache")
        .join(&registry)
        .join(&file);
    let mut bytes = std::fs::read(&part).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&part, &bytes).unwrap();
    let tampered = run("d", &store);
    let err = String::from_utf8_lossy(&tampered.stderr).into_owned();
    assert!(!tampered.status.success(), "{err}");
    assert!(
        err.contains("packages: cargo: left out 1 files whose bytes changed since the bake"),
        "{err}"
    );
    assert!(!seeded.exists());
    // A store baked from other bytes under the crate's name, its rows true to them: Cargo.lock
    // refuses them, and the build doesn't get them.
    let forged = r.root.join("forged");
    let at = forged.join("registry/cache").join(&registry);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join(&file), b"not the crate Cargo.lock pins").unwrap();
    let forged_store = r.root.join("forged-packages");
    let baked = r
        .hushrun()
        .args(["packages", "bake", "--no-sign", "--out"])
        .arg(&forged_store)
        .arg("--harvest")
        .arg(format!("cargo={}", forged.display()))
        .output()
        .unwrap();
    assert!(baked.status.success());
    let forged_run = run("e", &forged_store);
    let err = String::from_utf8_lossy(&forged_run.stderr).into_owned();
    assert!(!forged_run.status.success(), "{err}");
    assert!(
        err.contains("packages: cargo: left out 1 files whose bytes changed since the bake"),
        "{err}"
    );
    assert!(!seeded.exists());

    // `restore` seeds outside a run, in CI too, unsigned: Cargo.lock is the evidence.
    std::fs::write(&part, {
        bytes[last] ^= 1;
        &bytes
    })
    .unwrap();
    let restore = r
        .hushrun()
        .args(["packages", "restore"])
        .env("CI", "true")
        .env("CARGO_HOME", &home)
        .env("HUSHRUN_PACKAGES_LOWER", &store)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&restore.stdout).into_owned();
    assert!(restore.status.success(), "{out}");
    assert!(
        out.contains("packages: cargo: seeded 1 files into "),
        "{out}"
    );
    assert!(seeded.is_file());
}
