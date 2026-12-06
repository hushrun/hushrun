//! What a block records about itself beside its files (B-13): the store keeps it as the block's
//! description and a reuse reads it back.
//!
//! Every path in it that lay under a root is a placeholder, so a reuse writes this folder's
//! paths. The top-level `"repository"` is what `hushrun build status` groups blocks by.

use hushrun_core::Digest;
use serde::{Deserialize, Serialize};

use crate::depinfo::{DepInfo, EnvDep};
use crate::key::PlaceKind;
use crate::messages;
use crate::model::Class;
use crate::portable::Portability;

/// The schema name every description carries. One with another name is not read.
pub const SCHEMA: &str = "hushrun.build.description/4";

/// What one output file of a block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutputKind {
    /// The `.rmeta`.
    Metadata,
    /// The linked output: `.rlib`, a proc macro's library, a program.
    Link,
    /// A debug object a program names (macOS keeps them beside it).
    DebugObject,
    /// A file of a program's debug bundle (`<program>.dSYM/...`, B-9): its name is its path
    /// from the output folder. The bundle is put back as one folder (B-12).
    DebugBundle,
}

impl OutputKind {
    /// Whether the file belongs to a folder the block carries whole, rather than lying
    /// directly in the output folder.
    pub const fn in_bundle(self) -> bool {
        matches!(self, OutputKind::DebugBundle)
    }
}

/// One file of a block, by its name in the output folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// The file's name in the output folder, and in the block: a path from the output folder
    /// for a file of a debug bundle.
    pub name: String,
    /// What it is.
    pub kind: OutputKind,
    /// For a linked library, the digest of the crate metadata in it, taken from the bytes stored
    /// ([`crate::metadata::digest`]): what a reuse's record names it by (B-6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Digest>,
}

/// One `# env-dep:` line, with roots in its value as placeholders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEnv {
    /// The variable's name.
    pub name: String,
    /// Its value, or `None` when it was unset.
    pub value: Option<String>,
}

/// A dep-info file in parsed form, with roots as placeholders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredDepInfo {
    /// The outputs it names.
    pub targets: Vec<String>,
    /// The files it lists.
    pub files: Vec<String>,
    /// The variables it lists.
    pub env: Vec<StoredEnv>,
}

impl StoredDepInfo {
    /// The dep-info with every path and value changed by `map` (to placeholders).
    pub fn of(info: &DepInfo, map: impl Fn(&str) -> String) -> StoredDepInfo {
        StoredDepInfo {
            targets: info.targets.iter().map(|t| map(t)).collect(),
            files: info.files.iter().map(|f| map(f)).collect(),
            env: info
                .env
                .iter()
                .map(|e| StoredEnv {
                    name: e.name.clone(),
                    value: e.value.as_deref().map(&map),
                })
                .collect(),
        }
    }

    /// The dep-info for this folder: each placeholder resolved by `map`, which fails for a root
    /// this call doesn't have.
    pub fn render<E>(&self, map: impl Fn(&str) -> Result<String, E>) -> Result<DepInfo, E> {
        Ok(DepInfo {
            targets: self
                .targets
                .iter()
                .map(|t| map(t))
                .collect::<Result<_, _>>()?,
            files: self
                .files
                .iter()
                .map(|f| map(f))
                .collect::<Result<_, _>>()?,
            env: self
                .env
                .iter()
                .map(|e| {
                    Ok(EnvDep {
                        name: e.name.clone(),
                        value: e.value.as_deref().map(&map).transpose()?,
                    })
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

/// A block's description.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Description {
    /// [`SCHEMA`].
    pub schema: String,
    /// The repository that built it, when hushrun knew it.
    pub repository: Option<String>,
    /// What the compile produced.
    pub class: Class,
    /// `--crate-name`.
    pub crate_name: String,
    /// `CARGO_PKG_NAME`, when set.
    pub package: Option<String>,
    /// The first key (B-5). A dependent that can't load the block suspends it (B-15).
    pub step: Digest,
    /// What a proc macro is known by to its dependents (B-6): the second key computed without
    /// its place and without the link environment ([`crate::key::Observed::known_by`]).
    pub origin: Digest,
    /// Whether the block may move (B-10).
    pub place: PlaceKind,
    /// Whether the block may leave the machine, and why not ([`crate::portable::portable`]).
    pub portability: Portability,
    /// Its files, by name and kind, in the store's order.
    pub outputs: Vec<Output>,
    /// The dep-info file, in parsed form with placeholders. Not a file of the block: it holds
    /// real paths by design and is written for each folder.
    pub dep_info: StoredDepInfo,
    /// The messages rustc wrote, in the form it wrote them (B-12).
    pub messages: messages::Stored,
    /// How long rustc took, in milliseconds.
    pub rustc_ms: u64,
    /// When the block was built, in milliseconds since the epoch.
    pub built_ms: u64,
    /// For a linked output, its link environment (B-37): which file answered which request,
    /// each with its digest, so that two blocks that disagree can be compared; or why it is
    /// unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_environment: Option<crate::linkenv::LinkEnv>,
}

impl Description {
    /// The description as the store keeps it.
    pub fn to_value(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::to_value(self)
    }

    /// Reads a description the store gave back. `None` for another schema or a damaged one.
    pub fn from_value(value: &serde_json::Value) -> Option<Description> {
        let description: Description = serde_json::from_value(value.clone()).ok()?;
        (description.schema == SCHEMA).then_some(description)
    }

    /// Whether the output `name` is one that something starts or loads: the linked output of a
    /// program, a build script or a proc macro, which rustc writes with its run bits (B-12).
    pub fn starts(&self, name: &str) -> bool {
        self.class != Class::Library
            && self
                .outputs
                .iter()
                .any(|o| o.name == name && o.kind == OutputKind::Link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{Form, Recorder};

    fn description() -> Description {
        let mut recorder = Recorder::new(Vec::new(), Form::new(Some("json"), None, None));
        recorder
            .line(
                r#"{"$message_type":"artifact","artifact":"/w/out/liba.rmeta","emit":"metadata"}"#,
            )
            .unwrap();
        Description {
            schema: SCHEMA.into(),
            repository: Some("hushrun/hushrun".into()),
            class: Class::Library,
            crate_name: "a".into(),
            package: Some("a".into()),
            step: Digest::of(b"step"),
            origin: Digest::of(b"origin"),
            place: PlaceKind::Anywhere,
            portability: Portability {
                portable: false,
                reasons: vec![crate::portable::Reason::Tied],
                externs: Vec::new(),
                variables: Vec::new(),
                proof: Default::default(),
                link_environment: None,
            },
            outputs: vec![
                Output {
                    name: "liba.rmeta".into(),
                    kind: OutputKind::Metadata,
                    metadata: None,
                },
                Output {
                    name: "a.dSYM/Contents/Resources/DWARF/a".into(),
                    kind: OutputKind::DebugBundle,
                    metadata: None,
                },
            ],
            dep_info: StoredDepInfo {
                targets: vec!["{hushrun:out-dir}/a.d".into()],
                files: vec!["src/lib.rs".into()],
                env: vec![StoredEnv {
                    name: "X".into(),
                    value: None,
                }],
            },
            messages: recorder
                .finish()
                .store(|p| p.replace("/w/out", "{hushrun:out-dir}")),
            rustc_ms: 12,
            built_ms: 1_800_000_000_000,
            link_environment: None,
        }
    }

    // covers: B-13
    #[test]
    fn round_trips_and_names_its_repository_at_the_top() {
        let value = description().to_value().unwrap();
        assert_eq!(value["repository"], "hushrun/hushrun");
        assert_eq!(value["outputs"][1]["kind"], "debug-bundle");
        assert_eq!(value["portability"]["portable"], false);
        assert_eq!(value["portability"]["reasons"][0], "tied");
        assert_eq!(Description::from_value(&value), Some(description()));
        let mut other = value.clone();
        other["schema"] = "other/1".into();
        assert_eq!(Description::from_value(&other), None);
        assert_eq!(Description::from_value(&serde_json::json!({})), None);
    }

    #[test]
    fn dep_info_goes_through_placeholders_and_back() {
        let info = DepInfo {
            targets: vec!["/w/out/a.d".into()],
            files: vec!["src/lib.rs".into(), "/w/out/gen.rs".into()],
            env: vec![EnvDep {
                name: "OUT".into(),
                value: Some("/w/out".into()),
            }],
        };
        let stored = StoredDepInfo::of(&info, |p| p.replace("/w/out", "{o}"));
        assert_eq!(stored.files[1], "{o}/gen.rs");
        let back = stored
            .render(|p| Ok::<_, ()>(p.replace("{o}", "/v/out")))
            .unwrap();
        assert_eq!(back.targets, ["/v/out/a.d"]);
        assert_eq!(back.env[0].value.as_deref(), Some("/v/out"));
        assert!(stored.render(|_| Err::<String, _>("no root")).is_err());
    }
}
