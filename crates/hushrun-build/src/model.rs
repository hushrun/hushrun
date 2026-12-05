//! The words the modules share: mode, class, outcome, the reasons, roots and rooted paths.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The mode of reuse (B-1): one per user, `off` until the person turns it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Nothing is read from the store or written to it.
    #[default]
    Off,
    /// Every compile runs; blocks are stored and compared with what a reuse would have given.
    Observe,
    /// A compile whose block exists is not run.
    On,
}

impl Mode {
    /// The mode as the settings file and `HUSHRUN_BUILD` write it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Observe => "observe",
            Mode::On => "on",
        }
    }

    /// Reads a mode as written by [`Mode::as_str`]. Anything else is not a mode.
    pub fn parse(text: &str) -> Option<Mode> {
        match text {
            "off" => Some(Mode::Off),
            "observe" => Some(Mode::Observe),
            "on" => Some(Mode::On),
            _ => None,
        }
    }
}

/// What a person chose for programs on an Apple target (B-21): one per user. Nobody chose, or
/// someone chose `tied`; there is no way to choose a bundle for a run that shares nothing.
///
/// In `build.json` and in a run's `session.json` only `tied` is written. A `movable` found there
/// is what every hushrun up to 0.16 wrote on each save, whoever chose or didn't, so it reads as
/// nobody's choice, like a missing field; and a hushrun that old reads a missing field as its own
/// default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgramsSetting {
    /// Nobody chose: programs follow sharing ([`ProgramsSetting::in_a_run`]).
    #[default]
    #[serde(rename = "movable")]
    Follow,
    /// Programs are tied in every run.
    Tied,
}

impl ProgramsSetting {
    /// B-9, B-21: what the wrapper does with the programs of a run, the one definition for every
    /// reader. `shares` is whether the run shares or would ([`crate::session::Current::shares`]):
    /// only a block that may leave the machine is worth the `dsymutil` run its bundle costs.
    pub const fn in_a_run(self, shares: bool) -> Programs {
        match (self, shares) {
            (ProgramsSetting::Tied, _) | (ProgramsSetting::Follow, false) => Programs::Tied,
            (ProgramsSetting::Follow, true) => Programs::Movable,
        }
    }

    /// Whether nobody chose: such a setting is not written.
    pub fn is_follow(&self) -> bool {
        *self == ProgramsSetting::Follow
    }

    /// The setting in one word, for `hushrun build status`.
    pub const fn as_str(self) -> &'static str {
        match self {
            ProgramsSetting::Follow => "follow",
            ProgramsSetting::Tied => "tied",
        }
    }
}

/// What the wrapper does with a program on an Apple target in one run (B-9): decided by
/// [`ProgramsSetting::in_a_run`] and nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Programs {
    /// The program gets a debug bundle and may move to another folder or machine. A first build
    /// costs a `dsymutil` run per program and about twice the bytes stored.
    Movable,
    /// The program is compiled as asked and stored with the debug objects it names, tied to its
    /// target folder.
    Tied,
}

/// Which adapter a block belongs to, and so its kind on the wire (`hushrun_core::blocks`): the
/// `rustc` wrapper's blocks, or the Go cache program's (B-39). The kind is part of a block's
/// address, so the two never share one. Absent, in a record, a marker or a log line from before
/// Go, it is `rustc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The `rustc` wrapper's blocks, kind `rustc/1`.
    #[default]
    Rustc,
    /// The Go cache program's package archives, kind `go/1`.
    Go,
    /// The C and C++ launcher's objects, kind `cc/1` (B-60), with a manifest of their own per
    /// check and target triple.
    Cc,
    /// The Xcode service's values and the objects they reach, kind `xcode/1` (B-87), with a
    /// manifest of their own per check and Xcode build.
    Xcode,
    /// Gradle's task outputs, served to Gradle as its remote build cache, kind `gradle/1`
    /// (B-77), with a manifest of their own per check.
    Gradle,
    /// Maven's modules, served to Apache's build cache extension as its remote cache, kind
    /// `maven/1` (B-170), with a manifest of their own per check.
    Maven,
    /// The TypeScript helper's compiles, kind `tsc/1` (B-108).
    Tsc,
}

/// What is true of a kind wherever hushrun asks: one row per kind ([`Kind::facts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindFacts {
    /// The kind on the wire: the adapter and its keys' version.
    pub word: &'static str,
    /// A block's first key is its key, with no hints: the tool computes the key from everything
    /// a compile read (Go's, Xcode's).
    pub self_keyed: bool,
    /// The build tool keys the block itself and hushrun serves it as the tool's remote cache
    /// (Gradle's, Maven's). Its first key is its key too, but the relay asks of it what the
    /// tool's manifest names, never hints (B-80, B-174).
    pub tool_keyed: bool,
    /// A baked store carries it ([`crate::baked::KINDS`]).
    pub baked: bool,
    /// What its blocks are called in a line: "Gradle entries".
    pub label: &'static str,
}

impl Kind {
    /// Every kind, in the order the relay asks about them.
    pub const ALL: [Kind; 7] = [
        Kind::Rustc,
        Kind::Go,
        Kind::Cc,
        Kind::Gradle,
        Kind::Xcode,
        Kind::Maven,
        Kind::Tsc,
    ];

    /// The kind's row.
    pub const fn facts(self) -> KindFacts {
        let (word, self_keyed, tool_keyed, baked, label) = match self {
            Kind::Rustc => ("rustc/1", false, false, true, "Rust blocks"),
            Kind::Go => ("go/1", true, false, true, "Go archives"),
            Kind::Cc => (crate::cc::KIND, false, false, true, "C and C++ objects"),
            Kind::Xcode => (crate::xcode::KIND, true, false, false, "Xcode values"),
            Kind::Gradle => (crate::gradle::KIND, false, true, false, "Gradle entries"),
            Kind::Maven => (crate::maven::KIND, false, true, false, "Maven entries"),
            Kind::Tsc => (crate::tsc::KIND, false, false, false, "TypeScript blocks"),
        };
        KindFacts {
            word,
            self_keyed,
            tool_keyed,
            baked,
            label,
        }
    }

    /// The kind on the wire: the adapter and its keys' version.
    pub const fn word(self) -> &'static str {
        self.facts().word
    }

    /// The kind a block's description names (`"kind": "go/1"`); none, or another word, is
    /// `rustc`.
    pub fn of_description(description: &serde_json::Value) -> Kind {
        let word = description.get("kind").and_then(serde_json::Value::as_str);
        Kind::ALL
            .into_iter()
            .find(|kind| Some(kind.word()) == word)
            .unwrap_or(Kind::Rustc)
    }

    /// Whether a block's first key is its key, with no hints: Go's and Xcode's, whose tools
    /// compute the key from everything a compile read.
    pub const fn self_keyed(self) -> bool {
        self.facts().self_keyed
    }

    /// Whether the build tool keys the block itself and hushrun serves it as the tool's remote
    /// cache: Gradle's and Maven's entries, whose bytes needn't be the same from one execution
    /// to the next. Such a block goes up as class `other`, which the server keeps and never
    /// compares (B-81, B-175), and every class of it is fetched from its manifest (B-30).
    pub const fn tool_keyed(self) -> bool {
        self.facts().tool_keyed
    }

    /// Whether it is `rustc`, the default, which a line leaves out.
    pub fn is_rustc(&self) -> bool {
        *self == Kind::Rustc
    }
}

/// What a compiler call produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    /// A `lib` or `rlib`, also the metadata-only one `cargo check` asks for, and any compile that
    /// emits no `link`, of whatever crate type (B-160).
    Library,
    /// A `proc-macro`, loaded by the compiler itself.
    ProcMacro,
    /// A `bin` named `build_script_*`: the build script cargo then runs.
    BuildScript,
    /// Any other `bin`, or a test binary (`--test`).
    Program,
}

impl Class {
    /// Every class, for tests and tables.
    pub const ALL: [Class; 4] = [
        Class::Library,
        Class::ProcMacro,
        Class::BuildScript,
        Class::Program,
    ];

    /// The class as the run's log writes it. Stable.
    pub const fn as_str(self) -> &'static str {
        match self {
            Class::Library => "library",
            Class::ProcMacro => "proc-macro",
            Class::BuildScript => "build-script",
            Class::Program => "program",
        }
    }
}

/// Why a call ran exactly as asked, storing nothing (B-4, B-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PassedThrough {
    /// The first argument is not rustc: clippy's driver, or a compiler under another name.
    NotRustc,
    /// No `--crate-name`.
    NoCrateName,
    /// `--print`, `-vV` or a source of `-`: one of cargo's probes.
    Probe,
    /// An `@file` argument.
    ArgFile,
    /// A `--target` that names a file, or a name that is not one of the compiler's built-in
    /// targets: rustc would load `<name>.json` from `RUST_TARGET_PATH` or the working directory.
    TargetFile,
    /// A `--sysroot`: the standard library comes from a folder the compiler's identity doesn't
    /// cover.
    Sysroot,
    /// A `-Z` flag outside the short list of ones that read no file.
    Unstable,
    /// An `--extern` with no path other than `proc_macro`: rustc finds the crate through the
    /// search folders, and nothing hashes it.
    ExternWithoutPath,
    /// A `--remap-path-prefix` of the caller's.
    CallerRemap,
    /// `-C instrument-coverage`, `-C profile-generate` or `-C profile-use`.
    Instrumented,
    /// An `--emit` kind other than `dep-info`, `metadata` and `link`, or one written `kind=path`.
    Emit,
    /// More than one `--crate-type`.
    CrateTypes,
    /// A crate type of `cdylib`, `dylib`, `staticlib`, or one this crate doesn't know.
    CrateType,
    /// No `--out-dir`.
    NoOutDir,
    /// No `-C extra-filename`.
    NoExtraFilename,
    /// No `--json` with `artifacts`: cargo would not learn when an output is ready.
    NoArtifacts,
    /// The package is on the person's never-store list.
    NeverStore,
    /// The compiler's identity can't be established (B-17).
    Compiler,
    /// No `--crate-type` and no `--test`: the source may choose the type itself.
    NoCrateType,
    /// An `-o`: the output file is named instead of the output folder.
    OutputFile,
    /// An argument, the working directory or a keyed variable is not UTF-8.
    NotUtf8,
    /// An argument this crate doesn't know how to key (rule 6).
    UnknownArgument,
    /// A flag without its value, or a second source file.
    Malformed,
    /// The mode is `off`.
    Off,
    /// Running in CI (C-14's detection).
    Ci,
    /// Running on Windows.
    Windows,
    /// The settings file can't be read.
    Settings,
    /// The store can't be written.
    Store,
    /// A compile that asks for `-C incremental`, finds no block and already has its dep-info
    /// file: an edit in a warm target, kept incremental (B-9).
    Incremental,
    /// The call's roots can't be used (B-8): a relative working directory, a root of `/`.
    Roots,
}

impl PassedThrough {
    /// Every reason, for tests and tables.
    pub const ALL: [PassedThrough; 30] = [
        PassedThrough::NotRustc,
        PassedThrough::NoCrateName,
        PassedThrough::Probe,
        PassedThrough::ArgFile,
        PassedThrough::TargetFile,
        PassedThrough::Sysroot,
        PassedThrough::Unstable,
        PassedThrough::ExternWithoutPath,
        PassedThrough::CallerRemap,
        PassedThrough::Instrumented,
        PassedThrough::Emit,
        PassedThrough::CrateTypes,
        PassedThrough::CrateType,
        PassedThrough::NoOutDir,
        PassedThrough::NoExtraFilename,
        PassedThrough::NoArtifacts,
        PassedThrough::NeverStore,
        PassedThrough::Compiler,
        PassedThrough::NoCrateType,
        PassedThrough::OutputFile,
        PassedThrough::NotUtf8,
        PassedThrough::UnknownArgument,
        PassedThrough::Malformed,
        PassedThrough::Off,
        PassedThrough::Ci,
        PassedThrough::Windows,
        PassedThrough::Settings,
        PassedThrough::Store,
        PassedThrough::Incremental,
        PassedThrough::Roots,
    ];

    /// The reason as the run's log writes it. Stable: change it only with the log's readers.
    pub const fn as_str(self) -> &'static str {
        match self {
            PassedThrough::NotRustc => "not-rustc",
            PassedThrough::NoCrateName => "no-crate-name",
            PassedThrough::Probe => "probe",
            PassedThrough::ArgFile => "arg-file",
            PassedThrough::TargetFile => "target-file",
            PassedThrough::Sysroot => "sysroot",
            PassedThrough::Unstable => "unstable",
            PassedThrough::ExternWithoutPath => "extern-without-path",
            PassedThrough::CallerRemap => "caller-remap",
            PassedThrough::Instrumented => "instrumented",
            PassedThrough::Emit => "emit",
            PassedThrough::CrateTypes => "crate-types",
            PassedThrough::CrateType => "crate-type",
            PassedThrough::NoOutDir => "no-out-dir",
            PassedThrough::NoExtraFilename => "no-extra-filename",
            PassedThrough::NoArtifacts => "no-artifacts",
            PassedThrough::NeverStore => "never-store",
            PassedThrough::Compiler => "compiler",
            PassedThrough::NoCrateType => "no-crate-type",
            PassedThrough::OutputFile => "output-file",
            PassedThrough::NotUtf8 => "not-utf8",
            PassedThrough::UnknownArgument => "unknown-argument",
            PassedThrough::Malformed => "malformed",
            PassedThrough::Off => "off",
            PassedThrough::Ci => "ci",
            PassedThrough::Windows => "windows",
            PassedThrough::Settings => "settings",
            PassedThrough::Store => "store",
            PassedThrough::Incremental => "incremental",
            PassedThrough::Roots => "roots",
        }
    }
}

/// Why a compile that ran was not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotStored {
    /// rustc exited with an error.
    RustcFailed,
    /// A read file changed while compiling or carries a date at or after its start (B-11).
    Changed,
    /// The store's volume has less free space than `min_free_gb` (B-22).
    LowSpace,
    /// A native library (`-l`) named in a form whose file can't be found with certainty:
    /// `+verbatim`, a rename or `:file`, a kind this crate doesn't know (B-6).
    NativeOutside,
    /// The build script's saved output was not found.
    ScriptOutputMissing,
    /// The libraries handed to the linker could not be read (B-18).
    LinkInputs,
    /// The first key is suspended (B-15).
    Suspended,
    /// The dep-info file is missing, unreadable or not UTF-8.
    DepInfo,
    /// The store refused the block.
    StoreRefused,
    /// Computing a key failed before the compile; rustc ran as asked (B-19).
    Key,
    /// Reading the store failed before the compile; rustc ran as asked (B-19).
    StoreRead,
    /// Putting a block's files in place failed before any message; rustc ran as asked (B-12).
    Restore,
    /// Hashing what the compile read failed.
    Hash,
    /// Searching the outputs for the roots failed (B-10).
    Scan,
    /// The second compile that proves a root read through a variable failed (B-10).
    PlaceCheck,
    /// The compiler's messages could not be recorded.
    Messages,
    /// The fresh outputs could not be compared with the block's (B-16).
    Compare,
    /// The fresh outputs differ from the block's (B-16). The key is suspended.
    Differed,
    /// Storing was planned and nothing stopped it, but it was not tried.
    StoreSkipped,
    /// The outputs rustc announced are not the ones this call names, or lie outside the output
    /// folder.
    Outputs,
    /// A program wrote debug files beside it that a block doesn't carry (`.dSYM`, `.dwp`).
    DebugFiles,
    /// A read lies at a path that can't be keyed: not UTF-8, or not under the working
    /// directory's forms.
    Unkeyable,
    /// An input is not a regular file (a named pipe, a socket, a device): it is never opened,
    /// since opening one may block for ever (B-19).
    NotAFile,
}

impl NotStored {
    /// Every reason, for tests and tables.
    pub const ALL: [NotStored; 23] = [
        NotStored::RustcFailed,
        NotStored::Changed,
        NotStored::LowSpace,
        NotStored::NativeOutside,
        NotStored::ScriptOutputMissing,
        NotStored::LinkInputs,
        NotStored::Suspended,
        NotStored::DepInfo,
        NotStored::StoreRefused,
        NotStored::Key,
        NotStored::StoreRead,
        NotStored::Restore,
        NotStored::Hash,
        NotStored::Scan,
        NotStored::PlaceCheck,
        NotStored::Messages,
        NotStored::Compare,
        NotStored::Differed,
        NotStored::StoreSkipped,
        NotStored::Outputs,
        NotStored::DebugFiles,
        NotStored::Unkeyable,
        NotStored::NotAFile,
    ];

    /// The reason as the run's log writes it. Stable: change it only with the log's readers.
    pub const fn as_str(self) -> &'static str {
        match self {
            NotStored::RustcFailed => "rustc-failed",
            NotStored::Changed => "changed",
            NotStored::LowSpace => "low-space",
            NotStored::NativeOutside => "native-outside",
            NotStored::ScriptOutputMissing => "script-output-missing",
            NotStored::LinkInputs => "link-inputs",
            NotStored::Suspended => "suspended",
            NotStored::DepInfo => "dep-info",
            NotStored::StoreRefused => "store-refused",
            NotStored::Key => "key",
            NotStored::StoreRead => "store-read",
            NotStored::Restore => "restore",
            NotStored::Hash => "hash",
            NotStored::Scan => "scan",
            NotStored::PlaceCheck => "place-check",
            NotStored::Messages => "messages",
            NotStored::Compare => "compare",
            NotStored::Differed => "differed",
            NotStored::StoreSkipped => "store-skipped",
            NotStored::Outputs => "outputs",
            NotStored::DebugFiles => "debug-files",
            NotStored::Unkeyable => "unkeyable",
            NotStored::NotAFile => "not-a-file",
        }
    }
}

/// How one compiler call ended (B-3). Only [`crate::decide`] makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "outcome", content = "reason", rename_all = "kebab-case")]
pub enum Outcome {
    /// The block's files were put in place and rustc did not start.
    Reused,
    /// rustc ran and the store holds its block.
    BuiltAndStored,
    /// rustc ran and nothing was stored, for this reason.
    BuiltNotStored(NotStored),
    /// rustc ran exactly as asked, for this reason.
    PassedThrough(PassedThrough),
}

impl Outcome {
    /// The outcome's kind as the run's log writes it. Stable.
    pub const fn as_str(self) -> &'static str {
        match self {
            Outcome::Reused => "reused",
            Outcome::BuiltAndStored => "built-and-stored",
            Outcome::BuiltNotStored(_) => "built-not-stored",
            Outcome::PassedThrough(_) => "passed-through",
        }
    }

    /// The reason, for the two outcomes that carry one.
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Outcome::Reused | Outcome::BuiltAndStored => None,
            Outcome::BuiltNotStored(why) => Some(why.as_str()),
            Outcome::PassedThrough(why) => Some(why.as_str()),
        }
    }
}

/// The name of a root (B-8): a folder a compile's paths start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RootName {
    /// rustc's working directory.
    Workspace,
    /// `CARGO_MANIFEST_DIR`.
    Package,
    /// `OUT_DIR`: the build script's output.
    ScriptOut,
    /// `--out-dir`.
    OutDir,
    /// The i-th `-L dependency=` folder, counted from 0. Cargo 1.100's layout gives each
    /// dependency a folder of its own, so a crate can have hundreds.
    Deps(u16),
    /// A `-L native=`, `-L all=` or bare `-L` folder, by its place among all the `-L` flags,
    /// counted from 0: usually another package's build-script output (B-6, B-8).
    Native(u16),
    /// `CARGO_TARGET_DIR`, when it is absolute: cargo's target folder as the person named it.
    TargetDir,
    /// `CARGO_BUILD_TARGET_DIR`, when it is absolute.
    BuildTargetDir,
    /// `CARGO_TARGET_TMPDIR`: the folder cargo gives an integration test, under the target
    /// folder (B-5).
    TargetTmp,
    /// The i-th distinct folder a `CARGO_BIN_EXE_<name>` value is in, counted from 0 in the
    /// order of the variables' names: where cargo puts the package's programs for its tests.
    BinExe(u8),
    /// A base, not a root: the cargo home (`CARGO_HOME`, else `~/.cargo`), where registry and
    /// git packages lie. A path under it is recorded from it, so a key holds no machine's
    /// folder, but it is the same for every checkout on a machine: it never ties a block and is
    /// not searched for to decide a block's place (B-10).
    CargoHome,
    /// A base, not a root: the toolchain's folder (the sysroot), such as rustup's
    /// `toolchains/<name>`. Recorded and treated as [`RootName::CargoHome`] is.
    Toolchain,
    /// \[ADR 0095\] The home folder, `HOME`: a root only of [`crate::roots::Roots::of_checkout`],
    /// whose text a test binary's key replaces where no other root holds it (C-31). A compile's
    /// roots never have it.
    Home,
    /// \[ADR 0095\] The rustup home (`RUSTUP_HOME`, else `~/.rustup`): a root only of
    /// [`crate::roots::Roots::of_checkout`].
    RustupHome,
    /// \[ADR 0192\] Cargo's output folder for the profile (`target/debug`): the folder that holds
    /// the compile's first `-L dependency=` folder when that one is named `deps`. Cargo hands it
    /// to the loader in `LD_LIBRARY_PATH` (or `DYLD_FALLBACK_LIBRARY_PATH`) when it runs a test,
    /// and a cargo that test starts passes it on to every compile, a registry crate's among them,
    /// whose working directory is its package's folder and so holds no checkout. Last, so that the
    /// order of the names before it, which tied keys sort by, stays as it was.
    Profile,
}

impl RootName {
    /// Whether this is a base (the cargo home or the toolchain) rather than a root of the
    /// checkout: a path under it is named the same way on every machine, and it never ties a
    /// block to its folders.
    pub const fn is_base(self) -> bool {
        matches!(self, RootName::CargoHome | RootName::Toolchain)
    }

    /// The name as records and placeholders write it: `workspace`, `package`, `script-out`,
    /// `out-dir`, `deps-<i>`, `native-<i>`, `target-dir`, `build-target-dir`, `target-tmpdir`,
    /// `bin-exe-<i>`, `cargo-home`, `toolchain`, `home`, `rustup-home`, `profile-dir`. Stable.
    pub fn as_string(self) -> String {
        match self {
            RootName::Workspace => "workspace".to_string(),
            RootName::Package => "package".to_string(),
            RootName::ScriptOut => "script-out".to_string(),
            RootName::OutDir => "out-dir".to_string(),
            RootName::Deps(i) => format!("deps-{i}"),
            RootName::Native(i) => format!("native-{i}"),
            RootName::TargetDir => "target-dir".to_string(),
            RootName::BuildTargetDir => "build-target-dir".to_string(),
            RootName::TargetTmp => "target-tmpdir".to_string(),
            RootName::BinExe(i) => format!("bin-exe-{i}"),
            RootName::CargoHome => "cargo-home".to_string(),
            RootName::Toolchain => "toolchain".to_string(),
            RootName::Home => "home".to_string(),
            RootName::RustupHome => "rustup-home".to_string(),
            RootName::Profile => "profile-dir".to_string(),
        }
    }

    /// Reads a name written by [`RootName::as_string`]. `deps-01` is not a name: one value has
    /// one spelling.
    pub fn parse(text: &str) -> Option<RootName> {
        match text {
            "workspace" => Some(RootName::Workspace),
            "package" => Some(RootName::Package),
            "script-out" => Some(RootName::ScriptOut),
            "out-dir" => Some(RootName::OutDir),
            "target-dir" => Some(RootName::TargetDir),
            "build-target-dir" => Some(RootName::BuildTargetDir),
            "target-tmpdir" => Some(RootName::TargetTmp),
            "cargo-home" => Some(RootName::CargoHome),
            "toolchain" => Some(RootName::Toolchain),
            "home" => Some(RootName::Home),
            "rustup-home" => Some(RootName::RustupHome),
            "profile-dir" => Some(RootName::Profile),
            _ => {
                let (make, digits): (fn(u16) -> Option<RootName>, &str) =
                    if let Some(digits) = text.strip_prefix("deps-") {
                        (|i| Some(RootName::Deps(i)), digits)
                    } else if let Some(digits) = text.strip_prefix("bin-exe-") {
                        (|i| u8::try_from(i).ok().map(RootName::BinExe), digits)
                    } else {
                        (|i| Some(RootName::Native(i)), text.strip_prefix("native-")?)
                    };
                let i: u16 = digits.parse().ok()?;
                if i.to_string() != digits {
                    return None;
                }
                make(i)
            }
        }
    }
}

impl fmt::Display for RootName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_string())
    }
}

impl Serialize for RootName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RootName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        RootName::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not a root name")))
    }
}

/// A folder that names the machine a block was built on: an output or a record that holds one
/// keeps the block from leaving the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Folder {
    /// The cargo home.
    CargoHome,
    /// The rustup home.
    RustupHome,
    /// The home folder.
    Home,
}

/// A path recorded from a root: the root's name and the rest, `/`-separated, no leading slash.
/// An empty rest is the root itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Rooted {
    /// The root the path starts from.
    pub root: RootName,
    /// The path under it.
    pub rest: String,
}

/// Where a path lies (B-8).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Located {
    /// Under a root or a base (the cargo home, the toolchain): recorded from it, looked up
    /// under the current one.
    Rooted(Rooted),
    /// Under another shared folder (the rustup home outside the toolchain, the system's own):
    /// the same path for every checkout on this machine.
    Shared(String),
    /// Anywhere else, as an absolute path. A read here ties the block to its roots.
    Outside(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: B-30, B-45, B-63, B-81, B-175
    #[test]
    fn every_kind_has_one_row_and_the_row_says_what_was_said_kind_by_kind() {
        let words: Vec<&str> = Kind::ALL.iter().map(|k| k.word()).collect();
        assert_eq!(
            words,
            [
                "rustc/1", "go/1", "cc/1", "gradle/1", "xcode/1", "maven/1", "tsc/1"
            ]
        );
        for kind in Kind::ALL {
            let description = serde_json::json!({"kind": kind.word()});
            assert_eq!(Kind::of_description(&description), kind);
            assert_eq!(
                kind.facts().baked,
                crate::baked::KINDS.contains(&kind),
                "{kind:?}"
            );
            assert!(!(kind.self_keyed() && kind.tool_keyed()), "{kind:?}");
        }
        assert_eq!(Kind::of_description(&serde_json::json!({})), Kind::Rustc);
        assert_eq!(
            Kind::of_description(&serde_json::json!({"kind": "nx/1"})),
            Kind::Rustc
        );
        let self_keyed: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.self_keyed()).collect();
        assert_eq!(self_keyed, [Kind::Go, Kind::Xcode]);
        let tool_keyed: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.tool_keyed()).collect();
        assert_eq!(tool_keyed, [Kind::Gradle, Kind::Maven]);
        assert_eq!(Kind::Maven.facts().label, "Maven entries");
    }

    fn serde_name<T: Serialize>(value: &T) -> String {
        match serde_json::to_value(value).unwrap() {
            serde_json::Value::String(text) => text,
            other => panic!("not a string: {other}"),
        }
    }

    // covers: B-9, B-21
    #[test]
    fn programs_are_tied_unless_nobody_chose_and_the_run_shares() {
        use ProgramsSetting::{Follow, Tied};
        assert_eq!(Follow.in_a_run(false), Programs::Tied);
        assert_eq!(Follow.in_a_run(true), Programs::Movable);
        assert_eq!(Tied.in_a_run(false), Programs::Tied);
        assert_eq!(Tied.in_a_run(true), Programs::Tied);
        assert_eq!(ProgramsSetting::default(), Follow);
        // The files' words: `movable` is what earlier versions wrote for nobody's choice.
        let read = |text: &str| serde_json::from_str::<ProgramsSetting>(text);
        assert_eq!(read(r#""movable""#).unwrap(), Follow);
        assert_eq!(read(r#""tied""#).unwrap(), Tied);
        assert!(read(r#""follow""#).is_err());
        assert!(read(r#""auto""#).is_err());
        assert_eq!(serde_name(&Tied), "tied");
    }

    // covers: B-3
    #[test]
    fn written_names_match_serde_and_are_distinct() {
        let mut seen = std::collections::BTreeSet::new();
        for why in PassedThrough::ALL {
            assert_eq!(serde_name(&why), why.as_str());
            let back: PassedThrough =
                serde_json::from_value(serde_json::Value::String(why.as_str().into())).unwrap();
            assert_eq!(back, why);
            assert!(seen.insert(("p", why.as_str())));
        }
        for why in NotStored::ALL {
            assert_eq!(serde_name(&why), why.as_str());
            assert!(seen.insert(("n", why.as_str())));
        }
        for class in Class::ALL {
            assert_eq!(serde_name(&class), class.as_str());
        }
    }

    // covers: B-3
    #[test]
    fn outcome_serializes_kind_and_reason() {
        let cases = [
            (Outcome::Reused, r#"{"outcome":"reused"}"#),
            (Outcome::BuiltAndStored, r#"{"outcome":"built-and-stored"}"#),
            (
                Outcome::BuiltNotStored(NotStored::Changed),
                r#"{"outcome":"built-not-stored","reason":"changed"}"#,
            ),
            (
                Outcome::PassedThrough(PassedThrough::NotRustc),
                r#"{"outcome":"passed-through","reason":"not-rustc"}"#,
            ),
        ];
        for (outcome, json) in cases {
            assert_eq!(serde_json::to_string(&outcome).unwrap(), json);
            assert_eq!(serde_json::from_str::<Outcome>(json).unwrap(), outcome);
            let kind: serde_json::Value = serde_json::from_str(json).unwrap();
            assert_eq!(kind["outcome"], outcome.as_str());
        }
        assert_eq!(
            Outcome::BuiltNotStored(NotStored::LowSpace).reason(),
            Some("low-space")
        );
        assert_eq!(Outcome::Reused.reason(), None);
    }

    // covers: B-8
    #[test]
    fn root_names_have_one_spelling() {
        for name in [
            RootName::Workspace,
            RootName::Package,
            RootName::ScriptOut,
            RootName::OutDir,
            RootName::Deps(0),
            RootName::Deps(255),
            RootName::Deps(433),
            RootName::Deps(u16::MAX),
            RootName::Native(0),
            RootName::Native(17),
            RootName::Native(434),
            RootName::TargetDir,
            RootName::BuildTargetDir,
            RootName::TargetTmp,
            RootName::BinExe(0),
            RootName::BinExe(3),
            RootName::CargoHome,
            RootName::Toolchain,
            RootName::Profile,
        ] {
            assert_eq!(RootName::parse(&name.as_string()), Some(name));
            assert_eq!(serde_name(&name), name.as_string());
        }
        for bad in [
            "deps-01",
            "deps-65536",
            "native-65536",
            "bin-exe-256",
            "deps-",
            "deps--1",
            "native-01",
            "native-",
            "bin-exe-01",
            "bin-exe-",
            "target-tmp",
            "Workspace",
            "",
        ] {
            assert_eq!(RootName::parse(bad), None, "{bad}");
        }
        let located = Located::Rooted(Rooted {
            root: RootName::Deps(2),
            rest: "libx.rlib".into(),
        });
        let json = serde_json::to_string(&located).unwrap();
        assert_eq!(json, r#"{"rooted":{"root":"deps-2","rest":"libx.rlib"}}"#);
        assert_eq!(serde_json::from_str::<Located>(&json).unwrap(), located);
    }

    #[test]
    fn mode_round_trips() {
        for mode in [Mode::Off, Mode::Observe, Mode::On] {
            assert_eq!(Mode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(Mode::parse("ON"), None);
    }
}
