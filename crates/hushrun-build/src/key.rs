//! The two keys (B-5, B-6): what was asked, and what was read.
//!
//! Each key is the SHA-256 of the JCS form of a JSON array whose first element is a schema name
//! and whose second is the parts. Lists are sorted before hashing, so the order a caller found
//! things in never changes a key; two entries for one thing that disagree are an error.
//! Everything here is text: a value that isn't UTF-8 can't be keyed, and the wrapper turns that
//! error into a pass-through.

use std::collections::BTreeMap;
use std::ffi::OsStr;

use hushrun_core::Digest;
use serde::{Deserialize, Serialize};

use crate::model::{Located, RootName};

/// The schema of the first key. v6: the compiler by content, the cargo home and the toolchain
/// named as bases. v7: no compile sees the toolchain's sources.
pub const STEP_SCHEMA: &str = "hushrun.build-step/v7";

/// The schema of the second key. v5: reads under the cargo home and the toolchain named as
/// bases, a proc macro named by what it was built from. v6: and by its metadata. v7: a library
/// that bundled nothing names its native folders without their static libraries. v8: only the
/// crate's own objects count as rustc's (a v7 hint judged by a member's suffix). v9: a block
/// that holds a machine's folder is keyed by that folder's value ([`Observed::bound`]). v10: a
/// library bundled nothing only when no member of its `.rlib` is a native library's member too.
/// v11: an archive in a native folder counts whatever its name. v12: a linked output's link
/// environment by content (B-37) in place of the linker's and the SDK's size and date.
pub const BLOCK_SCHEMA: &str = "hushrun.build-block/v12";

/// Why a key can't be computed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// A path, argument or value is not UTF-8.
    #[error("{0:?} is not UTF-8")]
    NotUtf8(String),
    /// Two entries for one thing disagree.
    #[error("two {part} entries for {what} disagree")]
    Conflict {
        /// The part of the key: `reads`, `env`, `externs`, …
        part: &'static str,
        /// The thing both entries name.
        what: String,
    },
    /// The parts have no canonical form.
    #[error("the key has no canonical form: {0}")]
    Canonical(String),
}

/// Text from the operating system, as the keys need it.
pub fn utf8(text: &OsStr) -> Result<String, KeyError> {
    text.to_str()
        .map(str::to_string)
        .ok_or_else(|| KeyError::NotUtf8(text.to_string_lossy().into_owned()))
}

/// What was asked (B-5): the parts of the first key. Roots in `args` and `env` are already
/// placeholders ([`crate::roots::Roots::to_placeholders`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// The compiler's identity (B-17).
    pub compiler: Digest,
    /// The arguments in order ([`crate::invocation::Invocation::key_args`]).
    pub args: Vec<String>,
    /// The keyed variables that are set. An unset one is absent, which differs from empty.
    pub env: BTreeMap<String, String>,
    /// What the wrapper adds to a linked output's compile besides the remaps (B-9), with roots
    /// as placeholders: `--print=link-args`, and on Apple targets the install name, the debug-map
    /// prefix and a program's bundle flags. Empty for a library, and then left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
}

impl Asked {
    /// The first key.
    pub fn key(&self) -> Result<Digest, KeyError> {
        digest(STEP_SCHEMA, self)
    }
}

/// What a read found.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadState {
    /// The file, by its SHA-256.
    Present(Digest),
    /// No file: a place a module could have been and wasn't.
    Absent,
}

/// One file the compile read, or could have read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Read {
    /// Where it is.
    pub at: Located,
    /// What was there.
    pub state: ReadState,
}

/// One variable the compile read (an `env-dep` line), or the build script declared.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EnvRead {
    /// Its name.
    pub name: String,
    /// Its value with roots replaced, or `None` when unset.
    pub value: Option<String>,
}

impl EnvRead {
    /// A variable read from the operating system.
    pub fn from_os(name: &OsStr, value: Option<&OsStr>) -> Result<EnvRead, KeyError> {
        Ok(EnvRead {
            name: utf8(name)?,
            value: value.map(utf8).transpose()?,
        })
    }
}

/// How an extern is known.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExternBy {
    /// By the SHA-256 of the file passed.
    Content(Digest),
    /// A proc macro whose block may move, by what it was built from and what a dependent's
    /// compiler reads from it ([`crate::metadata::name`]): the key of the block that produced
    /// it without its place and without the linker, the SDK and `dsymutil`
    /// ([`Observed::known_by`]), and the crate metadata in the file. The same sources,
    /// dependencies, flags and compiler give a macro that expands the same way whichever linker
    /// packed it, and the metadata is what a dependent is compiled against: a macro whose
    /// metadata came out different for any reason gives another key, never a dependent that
    /// fails to load.
    ProducedBy(Digest),
    /// No file was passed: `--extern proc_macro`. The name and options are all there is.
    Builtin,
}

/// One `--extern`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExternInput {
    /// The crate name.
    pub name: String,
    /// Its options, such as `priv` or `noprelude`.
    pub options: Vec<String>,
    /// What it is known by.
    pub by: ExternBy,
}

/// The entries of a folder that directly holds a read file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Shape {
    /// The folder.
    pub dir: Located,
    /// The names of its entries.
    pub names: Vec<String>,
}

/// One file under `OUT_DIR`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Generated {
    /// Its path under `OUT_DIR`, `/`-separated.
    pub rest: String,
    /// Its SHA-256.
    pub sha256: Digest,
}

/// A `-L native=`, `-L all=` or bare `-L` folder (B-6): a `#[link(kind = "static")]` in the
/// source bundles a static library found there into the crate, and the dep-info never lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NativeDir {
    /// The folder.
    pub dir: Located,
    /// The names of its entries; `None` when it doesn't exist.
    pub names: Option<Vec<String>>,
    /// Each static library directly in it (`*.a`, `*.lib`), by name and SHA-256.
    pub archives: Vec<(String, Digest)>,
}

/// What the build script declared, and what macros known to read unlisted files read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Declared {
    /// `rerun-if-changed` files (folders in full) and the macros' inputs.
    pub files: Vec<Read>,
    /// `rerun-if-env-changed` variables.
    pub env: Vec<EnvRead>,
    /// What each upward search found above every root (B-6 `declared`).
    #[serde(default)]
    pub above: Vec<FoundAbove>,
}

/// What a search for a file name walking up the folders found once it left every root and
/// shared folder (B-6 `declared`): the first file of that name, by its bytes, or none. A macro
/// that reads the first `.env` up from its folder depends on that file, not on where it is, so
/// the entry holds no folder above the roots and does not tie the block (B-8).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FoundAbove {
    /// The file name searched for.
    pub name: String,
    /// The last folder of the search that lies under a root or a shared folder: the search went
    /// on from the folder above it.
    pub below: Located,
    /// The first file of that name in the folders above `below`, by SHA-256, or absent.
    pub state: ReadState,
}

/// One library the linker was handed (B-18).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LinkLibrary {
    /// Where it is. Kept for the hint; the key holds only the digest.
    pub at: Located,
    /// Its SHA-256.
    pub sha256: Digest,
}

/// A program's link inputs (B-18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// Every library the linker was handed.
    pub libraries: Vec<LinkLibrary>,
    /// Every place the linker may take a file from besides those: each candidate for a library
    /// named with `-l` in each search folder, and the files options name (linker scripts,
    /// symbol lists), present or absent (B-6).
    pub files: Vec<Read>,
    /// The linker's identity: where it lies (B-8) and, for one under a root, its SHA-256, else
    /// its size and modification time, as one text; with the same for the linker `-fuse-ld`
    /// names, when there is one, and for the `dsymutil` that writes a program's debug bundle
    /// (B-9), when the compile runs one. Empty when the link environment is known
    /// (`environment`), which holds all of them by content (B-37).
    pub linker: String,
    /// The SDK, as one text. Empty when the link environment is known.
    pub sdk: String,
    /// The link environment's identity, E, when it is known (B-37): in the key in place of
    /// `linker` and `sdk`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Digest>,
    /// E's list, or why it is unknown: stored with the block (its description), never in a key
    /// but by `environment`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment_list: Option<crate::linkenv::LinkEnv>,
    /// Where the linker is. Kept for the hint; the key holds only `linker`.
    pub linker_path: Located,
    /// Where the linker `-fuse-ld` names is. Kept for the hint; the key holds only `linker`.
    pub ld_path: Option<Located>,
    /// Where the SDK is. Kept for the hint; the key holds only `sdk`.
    pub sdk_path: Option<Located>,
    /// Where the `dsymutil` the compile runs is. Kept for the hint; the key holds only `linker`.
    pub dsymutil_path: Option<Located>,
    /// The folders the C driver hands `ld` and those `ld` searches by itself, after rustc's own,
    /// in order: where a `-l` found in none of rustc's folders is looked for (B-6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<Located>,
    /// Each place in those folders the C runtime the standard library asks for may be (`-lc`,
    /// `-lm`, …, `-lSystem`, [`crate::link::C_RUNTIME`]), and each place a linker script found
    /// there names, present or absent. Like the linker and the SDK, and unlike `files`, left out
    /// of what a dependent names a proc macro by (B-6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub system: Vec<Read>,
    /// How to ask again which `ld` the link runs and where it looks. Kept for the hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<LinkQuery>,
}

/// What a hint keeps to ask again, before a lookup, which `ld` a link runs and where it looks
/// for libraries (B-7, B-18): never the answers, which follow the files as they are then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkQuery {
    /// The C driver as rustc named it, when that is a bare name: found again on the link's
    /// `PATH`. `None` when it is a path, the hint's `linker`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The entries the link command's `PATH` has before the one rustc inherited (the
    /// toolchain's own `bin`), roots replaced (B-8).
    pub path_before: Vec<String>,
    /// Whether the link command's `PATH` ends with the inherited one, which the lookup takes
    /// from its own variables; when it doesn't, `path_before` is all of it.
    pub path_inherits: bool,
    /// The driver's options the questions pass on ([`crate::link::LinkArgs::driver_flags`]),
    /// roots replaced.
    pub flags: Vec<String>,
    /// The sysroot the line gives `ld`, roots replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ld_sysroot: Option<String>,
    /// The driver as rustc named it, roots replaced: what E names it by (B-37).
    #[serde(default)]
    pub name: String,
    /// The line without its inputs and its output, roots replaced: the driver's dry run that E
    /// is computed from ([`crate::link::LinkArgs::dry_args`]). A hint without it is not
    /// followed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_args: Option<Vec<String>>,
    /// The variables the line set or removed, `PATH` excepted, roots replaced: the dry run
    /// runs with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, Option<String>)>,
}

/// The link part of a hint (B-18): what to hash and stat again before a lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkList {
    /// The libraries the linker was handed.
    pub libraries: Vec<Located>,
    /// The other places the linker may take a file from.
    #[serde(default)]
    pub files: Vec<Located>,
    /// Where the linker is (B-8).
    pub linker: Located,
    /// Where the linker `-fuse-ld` names is.
    pub ld: Option<Located>,
    /// Where the SDK is, if any.
    pub sdk: Option<Located>,
    /// Where the `dsymutil` a program's compile runs is (B-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsymutil: Option<Located>,
    /// The places of the C runtime in the driver's and `ld`'s folders ([`Link::system`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub system: Vec<Located>,
    /// How to ask again which `ld` runs and where it looks; a hint without it is not followed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<LinkQuery>,
}

/// Where a block may be reused (B-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// No output holds a root: anywhere on this machine.
    Anywhere,
    /// Only where the roots are these ([`crate::roots::Roots::tied`]).
    Tied(Vec<(RootName, String)>),
}

/// What was read (B-6): the parts of the second key, as a compile observed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observed {
    /// The first key.
    pub step: Digest,
    /// The files the dep-info lists, and the places a module could have been, as absent.
    pub reads: Vec<Read>,
    /// The `env-dep` lines.
    pub env: Vec<EnvRead>,
    /// Every `--extern`.
    pub externs: Vec<ExternInput>,
    /// Each place a native library named with `-l` may be in the `-L` folders, present or
    /// absent (B-6).
    pub native: Vec<Read>,
    /// Every `-L native=`, `all=` and bare folder: its names and its static libraries (B-6).
    pub native_dirs: Vec<NativeDir>,
    /// A library whose `.rlib` holds nothing but rustc's own members (its metadata and the
    /// objects named with its crate name and extra filename), none of them a member of a static
    /// library in its native folders, bundled none (B-6): its native folders are named without
    /// their static libraries' bytes, which are not in its own.
    #[serde(default)]
    pub bundles_nothing: bool,
    /// Every folder that directly holds a read file.
    pub shape: Vec<Shape>,
    /// Every file under `OUT_DIR`; `None` when the package has no build script.
    pub generated: Option<Vec<Generated>>,
    /// For a package not from a registry or git; `None` otherwise.
    pub declared: Option<Declared>,
    /// For a program; `None` otherwise.
    pub link: Option<Link>,
    /// Where the block may be reused.
    pub place: Place,
    /// The machine's folders the block holds (in an output, in a record, or through a variable
    /// that names a base), each with its forms on the machine that built it (B-10): such a block
    /// is reused only where they are the same. Empty for any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bound: Vec<(Bound, Vec<String>)>,
}

/// A folder of the machine whose value a block can hold (B-10): the three that outputs are
/// searched for, and the toolchain, which a variable can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bound {
    /// The cargo home.
    CargoHome,
    /// The rustup home.
    RustupHome,
    /// The home folder.
    Home,
    /// The toolchain's folder.
    Toolchain,
}

impl Observed {
    /// The second key.
    pub fn key(&self) -> Result<Digest, KeyError> {
        digest(BLOCK_SCHEMA, &self.body()?)
    }

    /// What a dependent names this block's linked library by when it may move (B-6): the key
    /// without its place and without the link environment (E, or the linker, the SDK and
    /// `dsymutil`),
    /// which differs between machines and doesn't change how a proc macro expands. The same as
    /// the key without its place for a block with no link part.
    pub fn known_by(&self) -> Result<Digest, KeyError> {
        let mut body = self.body()?;
        body.place = Place::Anywhere;
        body.bound = Vec::new();
        if let Some(link) = body.link.as_mut() {
            link.linker = String::new();
            link.sdk = String::new();
            link.environment = None;
            link.folders = Vec::new();
            link.system = Vec::new();
        }
        digest(BLOCK_SCHEMA, &body)
    }

    /// The second key's body, each part as a digest of its JCS form, and each list part's
    /// entries by what they name: what tells which part of two keys differs.
    pub fn parts(&self) -> Result<serde_json::Value, KeyError> {
        let body =
            serde_json::to_value(self.body()?).map_err(|e| KeyError::Canonical(e.to_string()))?;
        parts_of(&body)
    }

    fn body(&self) -> Result<BlockBody, KeyError> {
        Ok(BlockBody {
            step: self.step,
            reads: normalize(&self.reads, "reads", |r| r.at.clone())?,
            env: normalize(&self.env, "env", |e| e.name.clone())?,
            externs: normalize(&self.externs, "externs", |e| {
                (e.name.clone(), e.options.clone())
            })?,
            native: normalize(&self.native, "native", |r| r.at.clone())?,
            native_dirs: normalize(
                &self
                    .native_dirs
                    .iter()
                    .map(|dir| match self.bundles_nothing {
                        true => NativeDir {
                            archives: Vec::new(),
                            ..dir.clone()
                        },
                        false => dir.clone(),
                    })
                    .collect::<Vec<_>>(),
                "native folders",
                |d| d.dir.clone(),
            )?,
            bundles_nothing: self.bundles_nothing,
            bound: {
                let mut bound: Vec<(Bound, Vec<String>)> = self
                    .bound
                    .iter()
                    .map(|(name, forms)| {
                        let mut forms = forms.clone();
                        forms.sort();
                        forms.dedup();
                        (*name, forms)
                    })
                    .collect();
                bound.sort();
                bound.dedup();
                bound
            },
            shape: normalize_shape(&self.shape)?,
            generated: self
                .generated
                .as_ref()
                .map(|g| normalize(g, "generated", |g| g.rest.clone()))
                .transpose()?,
            declared: self
                .declared
                .as_ref()
                .map(|d| -> Result<_, KeyError> {
                    Ok(DeclaredBody {
                        files: normalize(&d.files, "declared files", |r| r.at.clone())?,
                        env: normalize(&d.env, "declared env", |e| e.name.clone())?,
                        above: normalize(&d.above, "declared above", |a| {
                            (a.name.clone(), a.below.clone())
                        })?,
                    })
                })
                .transpose()?,
            link: self
                .link
                .as_ref()
                .map(|link| -> Result<_, KeyError> {
                    let mut libraries: Vec<Digest> =
                        link.libraries.iter().map(|lib| lib.sha256).collect();
                    libraries.sort();
                    libraries.dedup();
                    Ok(LinkBody {
                        libraries,
                        files: normalize(&link.files, "link files", |r| r.at.clone())?,
                        linker: link.linker.clone(),
                        sdk: link.sdk.clone(),
                        environment: link.environment,
                        folders: link.folders.clone(),
                        // With E known, E holds the file `ld` takes for each name of the C
                        // runtime, found again at every link and lookup (B-37); a place it
                        // doesn't take (a static `libc.a` beside `libc.so` in a dynamic link)
                        // decides nothing ([ADR 0199]).
                        system: match link.environment {
                            Some(_) => Vec::new(),
                            None => normalize(&link.system, "link system", |r| r.at.clone())?,
                        },
                    })
                })
                .transpose()?,
            place: match &self.place {
                Place::Anywhere => Place::Anywhere,
                Place::Tied(roots) => {
                    let mut roots = roots.clone();
                    roots.sort();
                    roots.dedup();
                    Place::Tied(roots)
                }
            },
        })
    }
}

impl Asked {
    /// The first key's body, each part as a digest of its JCS form, with each argument and
    /// variable by itself: what tells which part of two keys differs.
    pub fn parts(&self) -> Result<serde_json::Value, KeyError> {
        let body = serde_json::to_value(self).map_err(|e| KeyError::Canonical(e.to_string()))?;
        parts_of(&body)
    }
}

/// A key body's parts: each top-level part by the digest of its JCS form, and, for a part that
/// is a list or a map, each entry by its digest too. A list's entries are named by what they
/// name (`at`, `dir`, `name` and `options`, or `rest`, as compact JSON with sorted keys) when
/// every entry has it, else by position.
fn parts_of(body: &serde_json::Value) -> Result<serde_json::Value, KeyError> {
    use serde_json::{Map, Value};
    let jcs = |value: &Value| {
        hushrun_core::jcs::digest(value)
            .map(|d| Value::String(d.to_string()))
            .map_err(|e| KeyError::Canonical(e.to_string()))
    };
    let label = |item: &Value| -> Option<String> {
        ["at", "dir", "rest"]
            .iter()
            .find_map(|field| item.get(field))
            .map(Value::to_string)
            .or_else(|| {
                let name = item.get("name")?;
                Some(match item.get("options") {
                    Some(options) => format!("{name} {options}"),
                    None => name.to_string(),
                })
            })
    };
    let mut out = Map::new();
    let Value::Object(members) = body else {
        return jcs(body);
    };
    for (name, value) in members {
        let entries = match value {
            Value::Array(items) => {
                let labels: Option<Vec<String>> = items.iter().map(label).collect();
                match labels {
                    Some(labels) if !labels.is_empty() => Some(Value::Object(
                        labels
                            .into_iter()
                            .zip(items)
                            .map(|(l, item)| Ok((l, jcs(item)?)))
                            .collect::<Result<_, KeyError>>()?,
                    )),
                    _ => Some(Value::Array(
                        items.iter().map(jcs).collect::<Result<_, _>>()?,
                    )),
                }
            }
            Value::Object(map) => Some(Value::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), jcs(v)?)))
                    .collect::<Result<_, KeyError>>()?,
            )),
            _ => None,
        };
        let mut part = Map::new();
        part.insert("digest".into(), jcs(value)?);
        if let Some(entries) = entries {
            part.insert("entries".into(), entries);
        }
        out.insert(name.clone(), Value::Object(part));
    }
    Ok(Value::Object(out))
}

/// The second key's parts, sorted, as they are hashed.
#[derive(Serialize, Clone)]
struct BlockBody {
    step: Digest,
    reads: Vec<Read>,
    env: Vec<EnvRead>,
    externs: Vec<ExternInput>,
    native: Vec<Read>,
    native_dirs: Vec<NativeDir>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    bundles_nothing: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    bound: Vec<(Bound, Vec<String>)>,
    shape: Vec<Shape>,
    generated: Option<Vec<Generated>>,
    declared: Option<DeclaredBody>,
    link: Option<LinkBody>,
    place: Place,
}

#[derive(Serialize, Clone)]
struct DeclaredBody {
    files: Vec<Read>,
    env: Vec<EnvRead>,
    above: Vec<FoundAbove>,
}

#[derive(Serialize, Clone)]
struct LinkBody {
    libraries: Vec<Digest>,
    files: Vec<Read>,
    linker: String,
    sdk: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment: Option<Digest>,
    /// In order: the order is the search's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    folders: Vec<Located>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    system: Vec<Read>,
}

/// Sorts `items` by what they name, drops exact repeats, and rejects two that name one thing
/// differently.
fn normalize<T, K>(
    items: &[T],
    part: &'static str,
    key: impl Fn(&T) -> K,
) -> Result<Vec<T>, KeyError>
where
    T: Ord + Clone + std::fmt::Debug,
    K: Ord + std::fmt::Debug,
{
    let mut out = items.to_vec();
    out.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.cmp(b)));
    out.dedup();
    for pair in out.windows(2) {
        if key(&pair[0]) == key(&pair[1]) {
            return Err(KeyError::Conflict {
                part,
                what: format!("{:?}", key(&pair[0])),
            });
        }
    }
    Ok(out)
}

fn normalize_shape(shape: &[Shape]) -> Result<Vec<Shape>, KeyError> {
    let sorted: Vec<Shape> = shape
        .iter()
        .map(|s| {
            let mut names = s.names.clone();
            names.sort();
            names.dedup();
            Shape {
                dir: s.dir.clone(),
                names,
            }
        })
        .collect();
    normalize(&sorted, "shape", |s| s.dir.clone())
}

fn digest(schema: &str, body: &impl Serialize) -> Result<Digest, KeyError> {
    let body = serde_json::to_value(body).map_err(|e| KeyError::Canonical(e.to_string()))?;
    let value = serde_json::Value::Array(vec![schema.into(), body]);
    hushrun_core::jcs::digest(&value).map_err(|e| KeyError::Canonical(e.to_string()))
}

/// Whether the block was recorded movable or tied. The hint keeps only this: the roots a tied
/// block needs are always this call's own, never the ones recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlaceKind {
    /// Recorded as [`Place::Anywhere`].
    Anywhere,
    /// Recorded as [`Place::Tied`].
    Tied,
}

impl PlaceKind {
    /// The place to key a lookup with, from this call's roots.
    pub fn place(self, tied: Vec<(RootName, String)>) -> Place {
        match self {
            PlaceKind::Anywhere => Place::Anywhere,
            PlaceKind::Tied => Place::Tied(tied),
        }
    }
}

/// The declared part of a hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredList {
    /// The files to hash.
    pub files: Vec<Located>,
    /// The variables to read.
    pub env: Vec<String>,
}

/// The hint of B-7: what to hash before a lookup, from what an earlier compile of the same
/// first key read. Never trusted: the files are hashed as they are now, and a wrong list gives
/// a key nobody recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadList {
    /// The files, including the places recorded as absent.
    pub reads: Vec<Located>,
    /// The variable names.
    pub env: Vec<String>,
    /// The folders whose entries to list.
    pub shape: Vec<Located>,
    /// Whether to hash every file under `OUT_DIR`.
    pub generated: bool,
    /// What the build script declared, when that part applies.
    pub declared: Option<DeclaredList>,
    /// For a linked output, what the linker was handed.
    pub link: Option<LinkList>,
    /// How the block was placed.
    pub place: PlaceKind,
    /// For a tied block, the digest of the roots it was recorded with ([`roots_digest`]). A
    /// lookup whose roots differ skips the hint before it opens anything: its paths outside
    /// every root are another checkout's (B-8).
    pub roots: Option<Digest>,
    /// The compile bundled no static library ([`Observed::bundles_nothing`]): the lookup names
    /// the native folders as it did. Whether a crate bundles one follows from what is keyed
    /// besides (its sources and flags), so a compile that bundles one never finds this key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bundles_nothing: bool,
    /// The machine's folders the block holds ([`Observed::bound`]): the lookup keys them by
    /// their values on this machine, so another value of one finds another block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bound: Vec<Bound>,
}

/// The digest of a call's roots as [`crate::roots::Roots::tied`] gives them, in any order.
pub fn roots_digest(tied: &[(RootName, String)]) -> Digest {
    let mut sorted = tied.to_vec();
    sorted.sort();
    sorted.dedup();
    let text: Vec<String> = sorted
        .iter()
        .map(|(name, path)| format!("{name}\0{path}"))
        .collect();
    Digest::of(text.join("\n").as_bytes())
}

impl ReadList {
    /// The hint an observed compile leaves for the next one, sorted.
    pub fn of(observed: &Observed) -> ReadList {
        fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
            items.sort();
            items.dedup();
            items
        }
        ReadList {
            reads: sorted(observed.reads.iter().map(|r| r.at.clone()).collect()),
            env: sorted(observed.env.iter().map(|e| e.name.clone()).collect()),
            shape: sorted(observed.shape.iter().map(|s| s.dir.clone()).collect()),
            generated: observed.generated.is_some(),
            declared: observed.declared.as_ref().map(|d| DeclaredList {
                files: sorted(d.files.iter().map(|r| r.at.clone()).collect()),
                env: sorted(d.env.iter().map(|e| e.name.clone()).collect()),
            }),
            link: observed.link.as_ref().map(|l| LinkList {
                libraries: sorted(l.libraries.iter().map(|lib| lib.at.clone()).collect()),
                files: sorted(l.files.iter().map(|r| r.at.clone()).collect()),
                linker: l.linker_path.clone(),
                ld: l.ld_path.clone(),
                sdk: l.sdk_path.clone(),
                dsymutil: l.dsymutil_path.clone(),
                system: sorted(l.system.iter().map(|r| r.at.clone()).collect()),
                query: l.query.clone(),
            }),
            place: match observed.place {
                Place::Anywhere => PlaceKind::Anywhere,
                Place::Tied(_) => PlaceKind::Tied,
            },
            roots: match &observed.place {
                Place::Anywhere => None,
                Place::Tied(roots) => Some(roots_digest(roots)),
            },
            bundles_nothing: observed.bundles_nothing,
            bound: sorted(observed.bound.iter().map(|(name, _)| *name).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rooted;

    fn d(byte: u8) -> Digest {
        Digest::from_bytes([byte; 32])
    }

    fn at(root: RootName, rest: &str) -> Located {
        Located::Rooted(Rooted {
            root,
            rest: rest.into(),
        })
    }

    fn asked() -> Asked {
        Asked {
            compiler: d(1),
            args: vec![
                "--crate-name=app".into(),
                "--edition=2024".into(),
                "src/lib.rs".into(),
                "--crate-type=lib".into(),
            ],
            env: BTreeMap::from([
                ("CARGO_PKG_NAME".into(), "app".into()),
                ("CARGO_MANIFEST_DIR".into(), "{hushrun:package}".into()),
            ]),
            added: Vec::new(),
        }
    }

    fn observed() -> Observed {
        Observed {
            step: d(2),
            reads: vec![
                Read {
                    at: at(RootName::Package, "src/lib.rs"),
                    state: ReadState::Present(d(3)),
                },
                Read {
                    at: at(RootName::Package, "src/util.rs"),
                    state: ReadState::Present(d(4)),
                },
                Read {
                    at: at(RootName::Package, "src/util/mod.rs"),
                    state: ReadState::Absent,
                },
                Read {
                    at: Located::Shared("/home/dev/.cargo/registry/src/x/lib.rs".into()),
                    state: ReadState::Present(d(5)),
                },
            ],
            env: vec![
                EnvRead {
                    name: "CARGO_PKG_VERSION".into(),
                    value: Some("0.1.0".into()),
                },
                EnvRead {
                    name: "APP_FLAG".into(),
                    value: None,
                },
            ],
            externs: vec![
                ExternInput {
                    name: "serde".into(),
                    options: vec![],
                    by: ExternBy::Content(d(6)),
                },
                ExternInput {
                    name: "serde_derive".into(),
                    options: vec![],
                    by: ExternBy::ProducedBy(d(7)),
                },
            ],
            native: vec![Read {
                at: at(RootName::Workspace, "vendor/libfoo.a"),
                state: ReadState::Present(d(10)),
            }],
            native_dirs: vec![NativeDir {
                dir: at(RootName::Native(3), ""),
                names: Some(vec!["libx.a".into(), "x.h".into()]),
                archives: vec![("libx.a".into(), d(11))],
            }],
            bundles_nothing: false,
            bound: Vec::new(),
            shape: vec![Shape {
                dir: at(RootName::Package, "src"),
                names: vec!["lib.rs".into(), "util.rs".into()],
            }],
            generated: Some(vec![Generated {
                rest: "gen.rs".into(),
                sha256: d(8),
            }]),
            declared: Some(Declared {
                files: vec![Read {
                    at: at(RootName::Package, "migrations/0001.sql"),
                    state: ReadState::Present(d(9)),
                }],
                env: vec![EnvRead {
                    name: "DATABASE_URL".into(),
                    value: None,
                }],
                above: vec![FoundAbove {
                    name: ".env".into(),
                    below: at(RootName::Workspace, ""),
                    state: ReadState::Absent,
                }],
            }),
            link: None,
            place: Place::Anywhere,
        }
    }

    // covers: B-5
    #[test]
    fn first_key_is_fixed() {
        assert_eq!(
            asked().key().unwrap().hex(),
            "9845ee648cfb553df63b7a9441144b665f331711c85a5e010421910f05b85b8f"
        );
        // The form, spelled out: the schema name first, then the parts in JCS order.
        let text = concat!(
            r#"["hushrun.build-step/v7",{"args":["--crate-name=app","--edition=2024","#,
            r#""src/lib.rs","--crate-type=lib"],"compiler":"sha256:"#,
            "0101010101010101010101010101010101010101010101010101010101010101",
            r#"","env":{"CARGO_MANIFEST_DIR":"{hushrun:package}","CARGO_PKG_NAME":"app"}}]"#,
        );
        assert_eq!(asked().key().unwrap(), Digest::of(text.as_bytes()));
    }

    // covers: B-10
    #[test]
    fn a_block_that_holds_a_machine_folder_is_keyed_by_its_value() {
        let base = observed();
        let mut one = observed();
        one.bound = vec![(Bound::CargoHome, vec!["/home/dev/.cargo".into()])];
        let mut two = observed();
        two.bound = vec![(Bound::CargoHome, vec!["/home/dev2/.cargo".into()])];
        assert_ne!(one.key().unwrap(), base.key().unwrap());
        assert_ne!(one.key().unwrap(), two.key().unwrap());
        // Forms in any order are one value.
        let mut both = observed();
        both.bound = vec![(
            Bound::CargoHome,
            vec!["/b/.cargo".into(), "/a/.cargo".into()],
        )];
        let mut again = observed();
        again.bound = vec![(
            Bound::CargoHome,
            vec!["/a/.cargo".into(), "/b/.cargo".into()],
        )];
        assert_eq!(both.key().unwrap(), again.key().unwrap());
        // What a dependent names a proc macro by leaves it out, as it leaves out the place.
        assert_eq!(one.known_by().unwrap(), two.known_by().unwrap());
        // The hint says which folders, never their values.
        assert_eq!(ReadList::of(&one), ReadList::of(&two));
        assert_eq!(ReadList::of(&one).bound, vec![Bound::CargoHome]);
    }

    // covers: B-6
    #[test]
    fn second_key_is_fixed() {
        assert_eq!(
            observed().key().unwrap().hex(),
            "c6d7792401d67c93fd3d51db8448371ba0c6d918db3e9d1899ed96c4ddab609f"
        );
    }

    // covers: B-5, B-21
    #[test]
    fn every_part_of_the_first_key_counts() {
        let base = asked().key().unwrap();
        let mut a = asked();
        a.compiler = d(9);
        assert_ne!(a.key().unwrap(), base);
        let mut a = asked();
        a.args.swap(0, 1);
        assert_ne!(a.key().unwrap(), base, "argument order counts");
        let mut a = asked();
        a.env.insert("CARGO_PKG_NAME".into(), "other".into());
        assert_ne!(a.key().unwrap(), base);
        let mut a = asked();
        a.env.insert("SDKROOT".into(), String::new());
        assert_ne!(a.key().unwrap(), base, "set to empty is not unset");
        // What the wrapper adds: a program set to `tied` and one set to `movable` differ.
        let mut tied = asked();
        tied.added = vec!["--print=link-args".into()];
        let mut movable = tied.clone();
        movable
            .added
            .extend(["-C".into(), "split-debuginfo=packed".into()]);
        assert_ne!(tied.key().unwrap(), base);
        assert_ne!(movable.key().unwrap(), tied.key().unwrap());
    }

    /// One change to an observed compile.
    type Change = fn(&mut Observed);

    // covers: B-6
    #[test]
    fn every_part_of_the_second_key_counts() {
        let base = observed().key().unwrap();
        let changes: Vec<(&str, Change)> = vec![
            ("step", |o| o.step = d(99)),
            ("a read's bytes", |o| {
                o.reads[0].state = ReadState::Present(d(99))
            }),
            ("a read becoming absent", |o| {
                o.reads[1].state = ReadState::Absent
            }),
            ("an absent candidate appearing", |o| {
                o.reads[2].state = ReadState::Present(d(99))
            }),
            ("a read under another root", |o| {
                o.reads[0].at = at(RootName::Workspace, "src/lib.rs")
            }),
            ("an env value becoming unset", |o| o.env[0].value = None),
            ("an unset env becoming empty", |o| {
                o.env[1].value = Some(String::new())
            }),
            ("an extern's digest", |o| {
                o.externs[0].by = ExternBy::Content(d(99))
            }),
            ("an extern known another way", |o| {
                o.externs[0].by = ExternBy::ProducedBy(d(6))
            }),
            ("an extern's options", |o| {
                o.externs[0].options = vec!["priv".into()]
            }),
            ("a native library's bytes", |o| {
                o.native[0].state = ReadState::Present(d(99))
            }),
            ("a native library gone", |o| {
                o.native[0].state = ReadState::Absent
            }),
            ("a static library in a native folder", |o| {
                o.native_dirs[0].archives[0].1 = d(99)
            }),
            ("a name in a native folder", |o| {
                o.native_dirs[0]
                    .names
                    .as_mut()
                    .unwrap()
                    .push("liby.a".into())
            }),
            ("a native folder gone", |o| o.native_dirs[0].names = None),
            ("an added shape name", |o| {
                o.shape[0].names.push("new.rs".into())
            }),
            ("a generated file", |o| o.generated = Some(vec![])),
            ("no build script", |o| o.generated = None),
            ("a declared file", |o| {
                if let Some(d) = o.declared.as_mut() {
                    d.files[0].state = ReadState::Absent;
                }
            }),
            ("a declared variable", |o| {
                if let Some(d) = o.declared.as_mut() {
                    d.env[0].value = Some("postgres://".into());
                }
            }),
            ("a file found above the roots", |o| {
                if let Some(declared) = o.declared.as_mut() {
                    declared.above[0].state = ReadState::Present(d(99));
                }
            }),
            ("a search above another folder", |o| {
                if let Some(d) = o.declared.as_mut() {
                    d.above[0].below = at(RootName::Package, "");
                }
            }),
            ("declared not applying", |o| o.declared = None),
            ("link inputs", |o| {
                o.link = Some(Link {
                    libraries: vec![],
                    files: vec![],
                    linker: "cc".into(),
                    sdk: String::new(),
                    linker_path: Located::Shared("/usr/bin/cc".into()),
                    ld_path: None,
                    sdk_path: None,
                    dsymutil_path: None,
                    folders: Vec::new(),
                    system: Vec::new(),
                    query: None,
                    environment: None,
                    environment_list: None,
                })
            }),
            ("a file the linker reads", |o| {
                o.link = Some(Link {
                    libraries: vec![],
                    files: vec![Read {
                        at: at(RootName::Workspace, "link.x"),
                        state: ReadState::Present(d(1)),
                    }],
                    linker: "cc".into(),
                    sdk: String::new(),
                    linker_path: Located::Shared("/usr/bin/cc".into()),
                    ld_path: None,
                    sdk_path: None,
                    dsymutil_path: None,
                    folders: Vec::new(),
                    system: Vec::new(),
                    query: None,
                    environment: None,
                    environment_list: None,
                })
            }),
            ("place", |o| {
                o.place = Place::Tied(vec![(RootName::Workspace, "/w".into())])
            }),
        ];
        let mut keys = std::collections::BTreeSet::from([base]);
        for (what, change) in changes {
            let mut o = observed();
            change(&mut o);
            let key = o.key().unwrap();
            assert_ne!(key, base, "{what}");
            assert!(keys.insert(key), "{what} gives a key seen before");
        }
    }

    // covers: B-18
    #[test]
    fn link_inputs_count_by_content() {
        let link = |libraries: Vec<LinkLibrary>, linker: &str, sdk: &str| {
            let mut o = observed();
            o.link = Some(Link {
                libraries,
                files: vec![],
                linker: linker.into(),
                sdk: sdk.into(),
                linker_path: Located::Shared("/usr/bin/cc".into()),
                ld_path: None,
                sdk_path: None,
                dsymutil_path: None,
                folders: Vec::new(),
                system: Vec::new(),
                query: None,
                environment: None,
                environment_list: None,
            });
            o.key().unwrap()
        };
        let lib = |rest: &str, byte| LinkLibrary {
            at: at(RootName::OutDir, rest),
            sha256: d(byte),
        };
        let base = link(
            vec![lib("a.rlib", 1), lib("b.rlib", 2)],
            "cc 10 5",
            "sdk 15",
        );
        assert_eq!(
            base,
            link(
                vec![lib("b.rlib", 2), lib("a.rlib", 1)],
                "cc 10 5",
                "sdk 15"
            )
        );
        assert_eq!(
            base,
            link(
                vec![lib("moved/a.rlib", 1), lib("b.rlib", 2)],
                "cc 10 5",
                "sdk 15"
            )
        );
        assert_ne!(
            base,
            link(
                vec![lib("a.rlib", 3), lib("b.rlib", 2)],
                "cc 10 5",
                "sdk 15"
            )
        );
        assert_ne!(
            base,
            link(
                vec![lib("a.rlib", 1), lib("b.rlib", 2)],
                "cc 10 6",
                "sdk 15"
            )
        );
        assert_ne!(
            base,
            link(
                vec![lib("a.rlib", 1), lib("b.rlib", 2)],
                "cc 10 5",
                "sdk 16"
            )
        );
    }

    fn linked(linker: &str, sdk: &str, byte: u8) -> Observed {
        let mut o = observed();
        o.link = Some(Link {
            libraries: vec![LinkLibrary {
                at: at(RootName::Deps(0), "libsyn.rlib"),
                sha256: d(byte),
            }],
            files: vec![Read {
                at: at(RootName::Toolchain, "lib/rustlib/x/lib/libSystem.tbd"),
                state: ReadState::Absent,
            }],
            linker: linker.into(),
            sdk: sdk.into(),
            linker_path: Located::Shared(format!("/usr/bin/{linker}")),
            ld_path: None,
            sdk_path: None,
            dsymutil_path: None,
            folders: Vec::new(),
            system: Vec::new(),
            query: None,
            environment: None,
            environment_list: None,
        });
        o
    }

    // covers: B-6, B-18
    #[test]
    fn the_c_runtime_and_the_folders_it_is_in_count_in_the_key_but_not_in_the_name() {
        let with = |folders: &[&str], system: u8, asked: u8| {
            let mut o = linked("cc 10 5\nld 1 2 3 4", "", 1);
            let link = o.link.as_mut().unwrap();
            link.folders = folders
                .iter()
                .map(|f| Located::Shared((*f).into()))
                .collect();
            link.system = vec![Read {
                at: Located::Shared("/usr/lib/x86_64-linux-gnu/libc.so.6".into()),
                state: ReadState::Present(d(system)),
            }];
            // A library a crate asked for, found in the same folders: in `files`.
            link.files.push(Read {
                at: Located::Shared("/usr/lib/x86_64-linux-gnu/libz.so".into()),
                state: ReadState::Present(d(asked)),
            });
            o
        };
        let base = with(&["/usr/lib/gcc/14", "/usr/lib"], 1, 1);
        // Another C library, other folders, the same folders in another order: other keys.
        for other in [
            with(&["/usr/lib/gcc/14", "/usr/lib"], 2, 1),
            with(&["/usr/lib/gcc/15", "/usr/lib"], 1, 1),
            with(&["/usr/lib", "/usr/lib/gcc/14"], 1, 1),
        ] {
            assert_ne!(base.key().unwrap(), other.key().unwrap());
            // A dependent names the macro the same: like the linker and the SDK.
            assert_eq!(base.known_by().unwrap(), other.known_by().unwrap());
        }
        // covers: B-37
        // E, in the key in place of the linker's text, is left out of the name as that was.
        let mut known = with(&["/usr/lib/gcc/14", "/usr/lib"], 1, 1);
        known.link.as_mut().unwrap().environment = Some(d(7));
        let mut other_e = known.clone();
        other_e.link.as_mut().unwrap().environment = Some(d(8));
        assert_ne!(known.key().unwrap(), other_e.key().unwrap());
        assert_ne!(known.key().unwrap(), base.key().unwrap());
        assert_eq!(known.known_by().unwrap(), other_e.known_by().unwrap());
        assert_eq!(known.known_by().unwrap(), base.known_by().unwrap());
        // With E known, the C runtime's places are E's: a place `ld` doesn't take (a static
        // `libc.a` beside `libc.so`, which a glibc patch release rewrites) changes no key.
        let mut known_other_c = with(&["/usr/lib/gcc/14", "/usr/lib"], 2, 1);
        known_other_c.link.as_mut().unwrap().environment = Some(d(7));
        assert_eq!(known.key().unwrap(), known_other_c.key().unwrap());
        // A library a crate asked for is in the name too.
        let asked = with(&["/usr/lib/gcc/14", "/usr/lib"], 1, 2);
        assert_ne!(base.key().unwrap(), asked.key().unwrap());
        assert_ne!(base.known_by().unwrap(), asked.known_by().unwrap());
        // A link with none of these keys as it did.
        let plain = linked("cc 10 5", "sdk 15", 1);
        let body = serde_json::to_value(plain.body().unwrap()).unwrap();
        assert!(body["link"].get("folders").is_none(), "{body}");
        assert!(body["link"].get("system").is_none(), "{body}");
    }

    // covers: B-6
    #[test]
    fn a_proc_macro_is_known_by_what_it_was_built_from_not_by_its_linker() {
        let here = linked("cc 10 5", "sdk 15", 1);
        // Another machine: another linker, another SDK, the same sources and libraries.
        let there = linked("ld.lld 99 1\ndsymutil x 1 2", "sdk 16", 1);
        assert_ne!(here.key().unwrap(), there.key().unwrap());
        assert_eq!(here.known_by().unwrap(), there.known_by().unwrap());
        // What it was linked from still counts, and so does every other part.
        assert_ne!(
            here.known_by().unwrap(),
            linked("cc 10 5", "sdk 15", 2).known_by().unwrap()
        );
        let mut read = linked("cc 10 5", "sdk 15", 1);
        read.reads[0].state = ReadState::Present(d(99));
        assert_ne!(here.known_by().unwrap(), read.known_by().unwrap());
        // Without its place, as before; and for a block with no link part, the key without its
        // place.
        let mut tied = here.clone();
        tied.place = Place::Tied(vec![(RootName::Workspace, "/w".into())]);
        assert_eq!(tied.known_by().unwrap(), here.known_by().unwrap());
        assert_eq!(observed().known_by().unwrap(), observed().key().unwrap());
    }

    // covers: B-5, B-6
    #[test]
    fn the_parts_of_two_keys_tell_which_part_differs() {
        let base = observed().parts().unwrap();
        let mut o = observed();
        o.reads[1].state = ReadState::Present(d(77));
        let changed = o.parts().unwrap();
        let differing: Vec<&String> = base
            .as_object()
            .unwrap()
            .iter()
            .filter(|(name, part)| changed[name.as_str()]["digest"] != part["digest"])
            .map(|(name, _)| name)
            .collect();
        assert_eq!(differing, ["reads"]);
        // Each read by where it is.
        let label = |at: Located| serde_json::to_value(at).unwrap().to_string();
        let entry = label(at(RootName::Package, "src/util.rs"));
        assert_ne!(
            base["reads"]["entries"][&entry],
            changed["reads"]["entries"][&entry]
        );
        let other = label(at(RootName::Package, "src/lib.rs"));
        assert_eq!(
            base["reads"]["entries"][&other],
            changed["reads"]["entries"][&other]
        );
        // The first key's arguments by position and its variables by name.
        let first = asked().parts().unwrap();
        let mut a = asked();
        a.env.insert("CARGO_PKG_NAME".into(), "other".into());
        let second = a.parts().unwrap();
        assert_eq!(first["args"], second["args"]);
        assert_ne!(
            first["env"]["entries"]["CARGO_PKG_NAME"],
            second["env"]["entries"]["CARGO_PKG_NAME"]
        );
        assert_eq!(first["compiler"], second["compiler"]);
    }

    // covers: B-6
    #[test]
    fn order_never_changes_the_key() {
        let base = observed().key().unwrap();
        let mut o = observed();
        o.reads.reverse();
        o.env.reverse();
        o.externs.reverse();
        o.shape[0].names.reverse();
        o.place = Place::Anywhere;
        assert_eq!(o.key().unwrap(), base);
        // A repeat that agrees is dropped.
        let mut o = observed();
        o.reads.push(o.reads[0].clone());
        o.shape[0].names.push("lib.rs".into());
        assert_eq!(o.key().unwrap(), base);
        // Tied roots in any order.
        let tied = |roots: Vec<(RootName, String)>| {
            let mut o = observed();
            o.place = Place::Tied(roots);
            o.key().unwrap()
        };
        assert_eq!(
            tied(vec![
                (RootName::Workspace, "/w".into()),
                (RootName::OutDir, "/w/t".into())
            ]),
            tied(vec![
                (RootName::OutDir, "/w/t".into()),
                (RootName::Workspace, "/w".into())
            ])
        );
    }

    // covers: B-6
    #[test]
    fn repeats_that_disagree_are_errors() {
        let mut o = observed();
        o.reads.push(Read {
            at: o.reads[0].at.clone(),
            state: ReadState::Absent,
        });
        assert!(matches!(
            o.key(),
            Err(KeyError::Conflict { part: "reads", .. })
        ));
        let mut o = observed();
        o.env.push(EnvRead {
            name: "APP_FLAG".into(),
            value: Some("1".into()),
        });
        assert!(matches!(
            o.key(),
            Err(KeyError::Conflict { part: "env", .. })
        ));
        let mut o = observed();
        o.externs.push(ExternInput {
            name: "serde".into(),
            options: vec![],
            by: ExternBy::Content(d(42)),
        });
        assert!(matches!(
            o.key(),
            Err(KeyError::Conflict {
                part: "externs",
                ..
            })
        ));
        let mut o = observed();
        o.shape.push(Shape {
            dir: at(RootName::Package, "src"),
            names: vec!["other.rs".into()],
        });
        assert!(matches!(
            o.key(),
            Err(KeyError::Conflict { part: "shape", .. })
        ));
        // The same name with other options is another extern.
        let mut o = observed();
        o.externs.push(ExternInput {
            name: "serde".into(),
            options: vec!["noprelude".into()],
            by: ExternBy::Content(d(42)),
        });
        assert!(o.key().is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn text_that_is_not_utf8_is_an_error() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![b'a', 0xff]);
        assert!(matches!(
            EnvRead::from_os(OsStr::new("X"), Some(&bad)),
            Err(KeyError::NotUtf8(_))
        ));
        assert!(matches!(
            EnvRead::from_os(&bad, None),
            Err(KeyError::NotUtf8(_))
        ));
        assert_eq!(
            EnvRead::from_os(OsStr::new("X"), None).unwrap(),
            EnvRead {
                name: "X".into(),
                value: None
            }
        );
    }

    // covers: B-7
    #[test]
    fn the_hint_lists_what_to_hash_and_never_the_roots() {
        let mut o = observed();
        o.place = Place::Tied(vec![(RootName::Workspace, "/w/ws".into())]);
        o.link = Some(Link {
            libraries: vec![LinkLibrary {
                at: at(RootName::OutDir, "liba.rlib"),
                sha256: d(1),
            }],
            files: vec![Read {
                at: at(RootName::Workspace, "link.x"),
                state: ReadState::Absent,
            }],
            linker: "cc".into(),
            sdk: String::new(),
            linker_path: Located::Shared("/usr/bin/cc".into()),
            ld_path: Some(Located::Shared("/usr/bin/ld.lld".into())),
            sdk_path: Some(Located::Outside("/sdk".into())),
            dsymutil_path: None,
            folders: Vec::new(),
            system: Vec::new(),
            query: None,
            environment: None,
            environment_list: None,
        });
        let hint = ReadList::of(&o);
        assert_eq!(hint.reads.len(), 4);
        assert!(
            hint.reads
                .contains(&at(RootName::Package, "src/util/mod.rs"))
        );
        assert_eq!(hint.env, ["APP_FLAG", "CARGO_PKG_VERSION"]);
        assert_eq!(hint.shape, [at(RootName::Package, "src")]);
        assert!(hint.generated);
        assert_eq!(
            hint.declared,
            Some(DeclaredList {
                files: vec![at(RootName::Package, "migrations/0001.sql")],
                env: vec!["DATABASE_URL".into()],
            })
        );
        assert_eq!(
            hint.link,
            Some(LinkList {
                libraries: vec![at(RootName::OutDir, "liba.rlib")],
                files: vec![at(RootName::Workspace, "link.x")],
                linker: Located::Shared("/usr/bin/cc".into()),
                ld: Some(Located::Shared("/usr/bin/ld.lld".into())),
                sdk: Some(Located::Outside("/sdk".into())),
                dsymutil: None,
                system: Vec::new(),
                query: None,
            })
        );
        assert_eq!(hint.place, PlaceKind::Tied);
        assert_eq!(
            hint.roots,
            Some(roots_digest(&[(RootName::Workspace, "/w/ws".into())]))
        );
        assert_ne!(
            roots_digest(&[(RootName::Workspace, "/w/ws".into())]),
            roots_digest(&[(RootName::Workspace, "/w/other".into())])
        );
        let json = serde_json::to_string(&hint).unwrap();
        assert!(!json.contains("/w/ws"), "{json}");
        assert_eq!(serde_json::from_str::<ReadList>(&json).unwrap(), hint);

        // A lookup in another checkout keys the place with its own roots: a block tied to the
        // first checkout is never found there.
        let here = hint
            .place
            .place(vec![(RootName::Workspace, "/w/ws".into())]);
        let there = hint
            .place
            .place(vec![(RootName::Workspace, "/w/other".into())]);
        let mut a = o.clone();
        a.place = here;
        let mut b = o.clone();
        b.place = there;
        assert_eq!(a.key().unwrap(), o.key().unwrap());
        assert_ne!(b.key().unwrap(), o.key().unwrap());

        let plain = ReadList::of(&observed());
        assert_eq!(plain.place, PlaceKind::Anywhere);
        assert_eq!(plain.roots, None);
        assert_eq!(plain.link, None);
        let mut none = observed();
        none.generated = None;
        none.declared = None;
        let hint = ReadList::of(&none);
        assert!(!hint.generated);
        assert_eq!(hint.declared, None);
    }
}
