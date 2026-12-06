//! A fake of the build protocol the CLI speaks to share build blocks (`{base}/v0/build/…`), for
//! one org at `http://127.0.0.1:<port>/o/<org>`, with an object store of its own beside it
//! (`http://127.0.0.1:<port>/store/<id>`). Every body is read and written with the wire types
//! of `hushrun_core::blocks`, so it can't drift from them.
//!
//! It keeps what a server keeps: the policy `open` answers, blocks by address and scope
//! (`uploading` until a `commit` finds their pack, then `stored`), hints, closes and reports.
//! `begin` answers `put`, `have`, or a refusal as the protocol says; `commit` asks the object
//! store; a lookup serves stored blocks in the scopes the caller reads. A results lookup carries
//! `Hushrun-Build: on` while the org shares, and when it doesn't, every build request answers the
//! 404 a server without them answers.
//!
//! Tests steer it: an answer forced for one address ([`FakeBuild::force_begin`],
//! [`FakeBuild::force_commit`]), a pause or a failure for a route ([`FakeBuild::delay`],
//! [`FakeBuild::fail`]), an object store held to a rate ([`FakeBuild::throttle_store`]), blocks
//! seeded or withdrawn ([`FakeBuild::put_block`], [`FakeBuild::withdraw`]). It counts every
//! request by route and keeps what each carried ([`FakeBuild::seen`]).
//!
//! gitlab.com CI jobs (B-48, B-49), as build-v0 §2.1 says the backend takes them: a token from
//! [`FakeBuild::gitlab_token`] is a bearer on build routes only (results refuse it, 403); every
//! request it carries must be signed by the job's key over `hushrun_core::blocks::job_message`
//! (401 `job_key_required`, `invalid_job_signature`); the job's first `open` binds the job to
//! that key, a request before it is 403 `job_not_opened`, and one with another key withdraws the
//! job (403 `job_withdrawn`, then and ever after). A person's or an agent token's build request
//! that carries a job header or `Hushrun-Id-Token` is 403. A results lookup's
//! `Hushrun-Id-Token` is kept ([`Seen::id_token`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use base64::Engine as _;
use hushrun_core::blocks::{
    self, Base64, BeginRequest, Class, CloseRequest, CommitRequest, Found, FoundHints, GetRequest,
    Hex32, HintsLookupRequest, HintsLookupResponse, HintsRequest, HintsResponse, Limits, Link,
    LookupRequest, LookupResponse, Mode, OpenRequest, Pair, Policy, PublishRequest, ReportRequest,
};
use serde_json::{Value, json};

use crate::http::{self, Reply, Request, Response, Server};

/// The routes the fake counts, pauses and fails by.
pub mod route {
    pub const RESULTS: &str = "results";
    pub const MACHINES: &str = "machines";
    pub const OPEN: &str = "open";
    pub const HINTS_LOOKUP: &str = "hints/lookup";
    pub const HINTS: &str = "hints";
    pub const LOOKUP: &str = "blocks/lookup";
    pub const BEGIN: &str = "blocks/begin";
    pub const COMMIT: &str = "blocks/commit";
    pub const CLOSE: &str = "close";
    pub const REPORT: &str = "blocks/report";
    /// \[ADR 0202\] `POST v0/build/blocks/get`: a pack sent by the server.
    pub const GET: &str = "blocks/get";
    pub const IMAGES: &str = "build/images";
    /// `GET /store/<id>`: a download.
    pub const STORE_GET: &str = "store-get";
    /// `PUT /store/<id>`: an upload.
    pub const STORE_PUT: &str = "store-put";
}

/// How long an upload link lives, as the protocol says.
pub const PUT_SECONDS: u32 = 900;
/// How long a download link lives.
pub const GET_SECONDS: u32 = 600;

/// A request the fake received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub method: String,
    /// One of [`route`]'s names, or the path for anything else.
    pub route: String,
    /// The whole path.
    pub path: String,
    /// The `Authorization` header, when there was one.
    pub authorization: Option<String>,
    /// The `Hushrun-Signature` header, when there was one.
    pub signature: Option<String>,
    /// The `Hushrun-Ci` header, when there was one: the caller says it runs in CI.
    pub ci: Option<String>,
    /// The `Hushrun-Id-Token` header, when there was one: a GitLab job's token on a results
    /// lookup (B-48).
    pub id_token: Option<String>,
    /// The `Hushrun-Job-Key` header, when there was one (B-49).
    pub job_key: Option<String>,
    /// The query's parameters, percent-decoded.
    pub query: Vec<(String, String)>,
    /// The body, but for the object store's, which is only counted.
    pub body: Vec<u8>,
}

/// Whether a block can be looked up yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockState {
    Uploading,
    Stored,
}

/// One block the fake keeps, in one scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub address: Hex32,
    pub scope: String,
    pub hint_address: Option<Hex32>,
    pub bytes: u64,
    pub pack_sha256: Hex32,
    pub outputs: Hex32,
    pub cost_ms: u32,
    pub class: Class,
    pub state: BlockState,
    /// The key id of the machine whose signature its `begin` carried.
    pub machine: Option<String>,
    /// How many upload links it was given.
    pub links: u32,
    /// Whether lookups serve it: [`FakeBuild::withdraw`] stops that.
    pub served: bool,
    /// How many lookups found it.
    pub uses: u32,
    object: String,
    link_expires: Option<Instant>,
}

struct Failure {
    route: String,
    status: u16,
    how: How,
    times: usize,
}

/// What an injected failure answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// An error of the status.
    Status,
    /// The status, with a body cut halfway.
    Cut,
    /// The status, with a body that is no JSON.
    NotJson,
}

struct Forced {
    address: Hex32,
    answer: Value,
    times: usize,
}

struct State {
    org: String,
    origin: String,
    sharing: bool,
    policy: Policy,
    blocks: Vec<Block>,
    objects: BTreeMap<String, Vec<u8>>,
    hints: BTreeMap<Hex32, Vec<Vec<u8>>>,
    suspended: BTreeSet<Hex32>,
    opens: Vec<OpenRequest>,
    /// Kinds `open` refuses with 400, as a server that doesn't know them would.
    unknown_kinds: BTreeSet<String>,
    /// The manifests kept, newest last: each close's, and those a test seeded.
    manifests: Vec<Kept>,
    closes: Vec<CloseRequest>,
    reports: Vec<ReportRequest>,
    begins: Vec<BeginRequest>,
    forced_begin: Vec<Forced>,
    /// `begin` refuses every block with this reason, this many more times.
    refuse_begins: Option<(String, usize)>,
    forced_commit: Vec<Forced>,
    delays: BTreeMap<String, Duration>,
    failures: Vec<Failure>,
    counts: BTreeMap<String, usize>,
    seen: Vec<Seen>,
    /// The link between the machines and the object store: one rate for all of its traffic.
    store_link: Arc<http::Link>,
    /// Bytes the object store was asked to send, whole or cut off.
    served_bytes: u64,
    /// \[ADR 0202\] What answers a download link instead of the store, as a sandbox's proxy
    /// refuses a host it doesn't allow: a status and a body.
    store_refusal: Option<(u16, String)>,
    /// ID tokens the fake's token endpoint issued, each with its expiry in seconds since the
    /// epoch, and how long a new one lives.
    id_tokens: Vec<(String, u64)>,
    id_token_seconds: u64,
    /// The audiences the token endpoint was asked for.
    audiences: Vec<String>,
    /// gitlab.com ID tokens the fake issued ([`FakeBuild::gitlab_token`]): each with its job
    /// and expiry.
    gitlab_tokens: Vec<(String, i64, u64)>,
    /// gitlab.com jobs by id: the key their first `open` bound, and whether they were withdrawn.
    gitlab_jobs: BTreeMap<i64, GitlabJob>,
    /// Every connection is closed unanswered, as a network that drops it does.
    unreachable: bool,
    /// \[ADR 0141\] A request with no token is taken as one the sandbox's network gave the
    /// agent token, as a network that adds the credential does (`HUSHRUN_AUTH=proxy`).
    proxy: bool,
    /// The paths of the requests dropped so.
    dropped: Vec<String>,
    /// B-70: the registry's images, as `POST v0/build/images` moves them.
    registry: Registry,
}

/// B-70: what the fake's registry keeps: the moving tag's image, each store's image (the fixed
/// tag, which never moves), each image's layers as its manifest names them, and what tests steer.
#[derive(Debug, Default)]
struct Registry {
    latest: Option<String>,
    fixed: BTreeMap<Hex32, String>,
    layers: BTreeMap<String, Vec<(String, u64)>>,
    publishes: Vec<PublishRequest>,
    newer: bool,
    corrupt: bool,
    forced: Vec<(u16, Value)>,
}

/// A gitlab.com job the fake knows (B-49).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitlabJob {
    /// The public key its first `open` bound it to, as `Hushrun-Job-Key` carried it.
    pub key: String,
    /// Another key came for it: nothing of it is taken any more.
    pub withdrawn: bool,
    /// How many of its requests verified, by route.
    pub signed: BTreeMap<String, usize>,
}

/// A manifest the fake keeps, as the backend keeps one per repository, check and platform: from
/// a close, or seeded by a test (with no repository and no platform: any).
#[derive(Debug, Clone)]
struct Kept {
    repository: Option<String>,
    check: Option<Hex32>,
    platform: Option<String>,
    /// The kind it was closed with, as the backend keeps one per kind too; a seeded one has
    /// none and answers any.
    kind: Option<String>,
    pairs: Vec<Pair>,
    /// The commit its close named.
    commit: Option<String>,
}

/// The manifest `open` answers, as the contract says ([`OpenRequest::check`]): for an `open`
/// naming a check, the newest kept for that check of the repository and platform, else none; for
/// one naming none, the newest kept of the repository and platform, whatever its check.
fn manifest_for(kept: &[Kept], open: &OpenRequest) -> (Vec<Pair>, Option<String>) {
    kept.iter()
        .rev()
        .find(|k| {
            k.repository
                .as_ref()
                .is_none_or(|r| Some(r) == open.repository.as_ref())
                && k.platform.as_ref().is_none_or(|p| *p == open.platform)
                && k.kind.as_ref().is_none_or(|kind| *kind == open.kind)
                // With no check, the newest build of any check that compiled something (or a
                // seeded one, as it is).
                && open.check.map_or(
                    !k.pairs.is_empty() || k.platform.is_none(),
                    |_| k.check == open.check,
                )
        })
        .map(|k| (k.pairs.clone(), k.commit.clone()))
        .unwrap_or_default()
}

/// A running fake of the build protocol for one org.
pub struct FakeBuild {
    server: Server,
    state: Arc<Mutex<State>>,
}

impl FakeBuild {
    /// A personal token the fake takes. Its `begin`s must be signed.
    pub const TOKEN: &'static str = "hru_fakebuild0123456789abcdefghijABCDEFGH";
    /// An agent token the fake takes. Its `begin`s must be signed too.
    pub const AGENT_TOKEN: &'static str = "hra_fakebuild0123456789abcdefghijABCDEFGH";

    /// A fake for the org `acme`.
    pub fn start() -> FakeBuild {
        FakeBuild::start_for("acme")
    }

    /// A fake for the org `org`, which answers at `/o/<org>` only.
    pub fn start_for(org: &str) -> FakeBuild {
        let store_link = http::Link::new();
        let state = Arc::new(Mutex::new(State {
            org: org.to_string(),
            origin: String::new(),
            sharing: true,
            policy: default_policy(),
            blocks: Vec::new(),
            objects: BTreeMap::new(),
            hints: BTreeMap::new(),
            suspended: BTreeSet::new(),
            opens: Vec::new(),
            unknown_kinds: BTreeSet::new(),
            manifests: Vec::new(),
            closes: Vec::new(),
            reports: Vec::new(),
            begins: Vec::new(),
            forced_begin: Vec::new(),
            refuse_begins: None,
            forced_commit: Vec::new(),
            delays: BTreeMap::new(),
            failures: Vec::new(),
            counts: BTreeMap::new(),
            seen: Vec::new(),
            store_link: store_link.clone(),
            served_bytes: 0,
            store_refusal: None,
            id_tokens: Vec::new(),
            id_token_seconds: 300,
            audiences: Vec::new(),
            gitlab_tokens: Vec::new(),
            gitlab_jobs: BTreeMap::new(),
            unreachable: false,
            proxy: false,
            dropped: Vec::new(),
            registry: Registry::default(),
        }));
        let shared = state.clone();
        let link = store_link;
        let server = Server::start_with(
            move |method, path| {
                (method == "PUT" && path.starts_with("/store/") && link.rate() > 0)
                    .then(|| link.clone())
            },
            move |request| handle(&shared, request),
        );
        state.lock().expect("fake build state").origin = server.url();
        FakeBuild { server, state }
    }

    /// What `ACTIONS_ID_TOKEN_REQUEST_TOKEN` must be for the fake's ID token endpoint.
    pub const ID_TOKEN_REQUEST: &'static str = "fake-id-token-request";

    /// The fake's ID token endpoint, as `ACTIONS_ID_TOKEN_REQUEST_URL` names one:
    /// `GET {origin}/id-token?audience=…`, with `ID_TOKEN_REQUEST` as its bearer. It issues a
    /// JWT-shaped token with an `exp`, which the org's routes take until it expires.
    pub fn id_token_url(&self) -> String {
        format!("{}/id-token", self.origin())
    }

    /// How long the ID tokens the endpoint issues from now on live, in seconds.
    pub fn set_id_token_seconds(&self, seconds: u64) {
        self.state().id_token_seconds = seconds;
    }

    /// The ID tokens issued so far, oldest first.
    pub fn id_tokens(&self) -> Vec<String> {
        self.state()
            .id_tokens
            .iter()
            .map(|(t, _)| t.clone())
            .collect()
    }

    /// The audiences ID tokens were asked for.
    pub fn audiences(&self) -> Vec<String> {
        self.state().audiences.clone()
    }

    /// B-48: a gitlab.com CI job's ID token for job `job`, as a job's `id_tokens:` gets one, whose
    /// audience is the org's URL and which lives an hour: JWT-shaped, with gitlab.com's issuer,
    /// a `jti` of its own and the job's id. Its signature is no one's: the fake takes the tokens
    /// it issued, by their text.
    pub fn gitlab_token(&self, job: i64) -> String {
        let audience = self.url();
        self.gitlab_token_with(job, |claims| claims["aud"] = Value::from(audience))
    }

    /// [`FakeBuild::gitlab_token`], with its claims changed by `change`: another audience, an
    /// expiry. The fake takes it whatever it says, as the tests that use it expect the CLI not
    /// to send it. `change` runs with the fake's state held: it calls nothing of the fake's.
    pub fn gitlab_token_with(&self, job: i64, change: impl FnOnce(&mut Value)) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut state = self.state();
        let mut claims = json!({
            "iss": "https://gitlab.com",
            "aud": format!("{}/o/{}", state.origin, state.org),
            "iat": now,
            "exp": now + 3600,
            "jti": format!("jti-{job}-{}", state.gitlab_tokens.len()),
            "job_id": job.to_string(),
            "project_id": "4242",
            "job_project_id": "4242",
            "ref_path": "refs/heads/main",
        });
        change(&mut claims);
        let exp = claims["exp"].as_u64().unwrap_or(0);
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
        };
        let token = format!(
            "{}.{}.{}",
            encode(&json!({"alg": "RS256", "kid": "fake"})),
            encode(&claims),
            encode(&json!("no one's signature"))
        );
        state.gitlab_tokens.push((token.clone(), job, exp));
        token
    }

    /// B-49: the gitlab.com jobs the fake knows, by id.
    pub fn gitlab_jobs(&self) -> BTreeMap<i64, GitlabJob> {
        self.state().gitlab_jobs.clone()
    }

    /// The org's URL: `http://127.0.0.1:<port>/o/<org>`.
    pub fn url(&self) -> String {
        format!("{}/o/{}", self.server.url(), self.state().org)
    }

    /// `http://127.0.0.1:<port>`, where the object store answers too.
    pub fn origin(&self) -> String {
        self.server.url()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("fake build state")
    }

    // --- the switch and the policy ---------------------------------------------------------

    /// Turns the org's sharing on or off. Off, a results lookup carries no header and every
    /// build request answers 404, as a server without them does.
    pub fn set_sharing(&self, on: bool) {
        self.state().sharing = on;
    }

    /// \[ADR 0141\] Answers every request with no token as if the sandbox's network had added the
    /// agent token, [`FakeBuild::AGENT_TOKEN`], to it. What each request carried itself is still
    /// what [`FakeBuild::seen`] keeps.
    pub fn add_credentials_as_a_proxy(&self) {
        self.state().proxy = true;
    }

    /// Changes what `open` answers.
    pub fn set_policy(&self, change: impl FnOnce(&mut Policy)) {
        change(&mut self.state().policy);
    }

    /// What `open` answers now.
    pub fn policy(&self) -> Policy {
        self.state().policy.clone()
    }

    /// The org's shared mode.
    pub fn set_mode(&self, mode: Mode) {
        self.state().policy.mode = Some(mode);
    }

    /// Where the caller writes (`None`: nowhere) and the scopes it reads, in order.
    pub fn set_scopes(&self, write: Option<&str>, read: &[&str]) {
        let mut state = self.state();
        state.policy.write = write.map(str::to_string);
        state.policy.writes = write.is_some();
        state.policy.read = read.iter().map(|s| s.to_string()).collect();
    }

    /// Seeds a manifest kept under no check, for any repository and platform: what an `open`
    /// naming no check answers until a close keeps a newer one. An `open` naming a check gets
    /// only that check's (kept from a close, or [`FakeBuild::set_check_manifest`]).
    pub fn set_manifest(&self, manifest: Vec<Pair>) {
        self.state().manifests.push(Kept {
            repository: None,
            check: None,
            platform: None,
            kind: None,
            pairs: manifest,
            commit: None,
        });
    }

    /// Seeds the manifest of kind `kind` (`gradle/1`), for any repository, check and platform.
    pub fn set_kind_manifest(&self, kind: &str, manifest: Vec<Pair>) {
        self.state().manifests.push(Kept {
            repository: None,
            check: None,
            platform: None,
            kind: Some(kind.to_string()),
            pairs: manifest,
            commit: None,
        });
    }

    /// Seeds the manifest of the check `check`, for any repository and platform.
    pub fn set_check_manifest(&self, check: Hex32, manifest: Vec<Pair>) {
        self.state().manifests.push(Kept {
            repository: None,
            check: Some(check),
            platform: None,
            kind: None,
            pairs: manifest,
            commit: None,
        });
    }

    // --- what tests steer --------------------------------------------------------------------

    /// Answers `begin` for `address` with `answer` (the members of one answer but the address,
    /// such as `{"answer": "refused", "reason": "busy"}`, or a word no version knows) the next
    /// `times` times it is named, instead of what the protocol says.
    pub fn force_begin(&self, address: Hex32, answer: Value, times: usize) {
        self.state().forced_begin.push(Forced {
            address,
            answer,
            times,
        });
    }

    /// Answers `commit` for `address` with the state `word` (`missing`, `gone`, `differs`, or a
    /// word no version knows) the next `times` times.
    pub fn force_commit(&self, address: Hex32, word: &str, times: usize) {
        self.state().forced_commit.push(Forced {
            address,
            answer: Value::String(word.to_string()),
            times,
        });
    }

    /// Answers every `open` of kind `kind` (`go/1`) with 400, as a server that doesn't know the
    /// kind would.
    pub fn refuse_kind(&self, kind: &str) {
        self.state().unknown_kinds.insert(kind.to_string());
    }

    /// Pauses every request of `route` by `pause` before it is answered.
    pub fn delay(&self, route: &str, pause: Duration) {
        self.state().delays.insert(route.to_string(), pause);
    }

    /// Answers the next `times` requests of `route` with `status` (503 with `Retry-After: 1`).
    pub fn fail(&self, route: &str, status: u16, times: usize) {
        self.inject(route, status, How::Status, times);
    }

    /// Answers the next `times` requests of `route` with 200 and a body cut halfway: the
    /// connection closes before the length its head promised.
    pub fn cut(&self, route: &str, times: usize) {
        self.inject(route, 200, How::Cut, times);
    }

    /// Answers the next `times` requests of `route` with 200 and a page that is no JSON, as a
    /// proxy or a captive portal answers.
    pub fn answer_no_json(&self, route: &str, times: usize) {
        self.inject(route, 200, How::NotJson, times);
    }

    fn inject(&self, route: &str, status: u16, how: How, times: usize) {
        self.state().failures.push(Failure {
            route: route.to_string(),
            status,
            how,
            times,
        });
    }

    /// Makes the whole server, the object store included, unreachable or reachable again: a
    /// request's connection is closed with no answer, and the request is not recorded among
    /// those [`FakeBuild::seen`] lists, only among [`FakeBuild::dropped`].
    pub fn set_unreachable(&self, unreachable: bool) {
        self.state().unreachable = unreachable;
    }

    /// Makes every link the fake gives from now on point at `origin` instead of its own object
    /// store: as for a sandbox behind an allow-list that reaches the backend and not the store,
    /// when nothing listens there.
    pub fn set_store_origin(&self, origin: &str) {
        self.state().origin = origin.trim_end_matches('/').to_string();
    }

    /// \[ADR 0202\] Answers every download link with `status` and `body` instead of the object,
    /// as a sandbox's egress proxy answers a host it doesn't allow (`None`: the store answers).
    pub fn set_store_refusal(&self, refusal: Option<(u16, &str)>) {
        self.state().store_refusal = refusal.map(|(status, body)| (status, body.to_string()));
    }

    /// The paths of the requests an unreachable server dropped, oldest first.
    pub fn dropped(&self) -> Vec<String> {
        self.state().dropped.clone()
    }

    /// Holds the object store's downloads and uploads, all together, to `bytes_per_second` (0:
    /// no limit): one link for every connection, so eight downloads at once share the rate.
    pub fn throttle_store(&self, bytes_per_second: u64) {
        self.state().store_link.set_rate(bytes_per_second);
    }

    /// Makes every upload link given so far expire now.
    pub fn expire_links(&self) {
        for block in &mut self.state().blocks {
            block.link_expires = Some(Instant::now());
        }
    }

    /// Refuses the next `times` blocks `begin` names, whatever they are, with `reason`
    /// (`suspended`, `too_large`, …).
    pub fn refuse_begins(&self, reason: &str, times: usize) {
        self.state().refuse_begins = Some((reason.to_string(), times));
    }

    /// Lists `address` as suspended in the repository: lookups name it and serve it not, and
    /// `begin` refuses it.
    pub fn suspend(&self, address: Hex32) {
        self.state().suspended.insert(address);
    }

    /// A stored block in `scope`, as if a machine had uploaded `pack`: its size and SHA-256
    /// computed, served from now on.
    pub fn put_block(
        &self,
        address: Hex32,
        scope: &str,
        pack: &[u8],
        outputs: Hex32,
        cost_ms: u32,
        class: Class,
    ) {
        let mut state = self.state();
        let object = object_id(scope, &address);
        state.objects.insert(object.clone(), pack.to_vec());
        state
            .blocks
            .retain(|b| !(b.address == address && b.scope == scope));
        state.blocks.push(Block {
            address,
            scope: scope.to_string(),
            hint_address: None,
            bytes: pack.len() as u64,
            pack_sha256: Hex32::sha256(pack),
            outputs,
            cost_ms,
            class,
            state: BlockState::Stored,
            machine: None,
            links: 0,
            served: true,
            uses: 0,
            object,
            link_expires: None,
        });
    }

    /// Stops serving `address` in every scope: its writer's authority lapsed, or it was
    /// deleted after a disagreement.
    pub fn withdraw(&self, address: Hex32) {
        for block in &mut self.state().blocks {
            if block.address == address {
                block.served = false;
            }
        }
    }

    /// Says of every block it holds that its compile took `cost_ms` where it was built.
    pub fn set_costs(&self, cost_ms: u32) {
        for block in &mut self.state().blocks {
            block.cost_ms = cost_ms;
        }
    }

    /// Forgets `address` in every scope, its objects too: evicted.
    pub fn evict(&self, address: Hex32) {
        let mut state = self.state();
        let gone: Vec<String> = state
            .blocks
            .iter()
            .filter(|b| b.address == address)
            .map(|b| b.object.clone())
            .collect();
        state.blocks.retain(|b| b.address != address);
        for object in gone {
            state.objects.remove(&object);
        }
    }

    /// A hint for the first key's address `address`, as if a machine had sent it.
    pub fn seed_hint(&self, address: Hex32, list: &[u8]) {
        keep_hint(&mut self.state(), address, list.to_vec());
    }

    // --- what tests read ---------------------------------------------------------------------

    /// B-70: the image the registry's moving tag names, as another bake moved it.
    pub fn set_latest_image(&self, digest: Option<&str>) {
        self.state().registry.latest = digest.map(str::to_string);
    }

    /// B-70: the image the registry's moving tag names.
    pub fn latest_image(&self) -> Option<String> {
        self.state().registry.latest.clone()
    }

    /// B-70: whether a newer run moved the moving tag, so that every publish is `not_newer`.
    pub fn set_newer_run(&self, newer: bool) {
        self.state().registry.newer = newer;
    }

    /// B-70: whether the registry answers other layer digests than an image's manifest names,
    /// as a backend whose bytes differ would.
    pub fn set_corrupt_layers(&self, corrupt: bool) {
        self.state().registry.corrupt = corrupt;
    }

    /// B-70: the next publishes answer `status` with `body`, in order, before anything else.
    pub fn force_publish(&self, status: u16, body: Value) {
        self.state().registry.forced.push((status, body));
    }

    /// B-70: every publish the registry was sent, read with the wire type.
    pub fn publishes(&self) -> Vec<PublishRequest> {
        self.state().registry.publishes.clone()
    }

    /// Every block, in every scope and state.
    pub fn blocks(&self) -> Vec<Block> {
        self.state().blocks.clone()
    }

    /// The stored blocks.
    pub fn stored(&self) -> Vec<Block> {
        self.blocks()
            .into_iter()
            .filter(|b| b.state == BlockState::Stored)
            .collect()
    }

    /// The block at `address`, the first scope that has it.
    pub fn block(&self, address: Hex32) -> Option<Block> {
        self.state()
            .blocks
            .iter()
            .find(|b| b.address == address)
            .cloned()
    }

    /// The bytes the object store holds for `address`, the first scope that has them.
    pub fn object(&self, address: Hex32) -> Option<Vec<u8>> {
        let state = self.state();
        let block = state.blocks.iter().find(|b| b.address == address)?;
        state.objects.get(&block.object).cloned()
    }

    /// The hints kept for `address`, newest first.
    pub fn hints(&self, address: Hex32) -> Vec<Vec<u8>> {
        self.state()
            .hints
            .get(&address)
            .cloned()
            .unwrap_or_default()
    }

    pub fn opens(&self) -> Vec<OpenRequest> {
        self.state().opens.clone()
    }

    pub fn closes(&self) -> Vec<CloseRequest> {
        self.state().closes.clone()
    }

    pub fn reports(&self) -> Vec<ReportRequest> {
        self.state().reports.clone()
    }

    pub fn begins(&self) -> Vec<BeginRequest> {
        self.state().begins.clone()
    }

    /// How many requests of `route` came.
    pub fn count(&self, route: &str) -> usize {
        self.state().counts.get(route).copied().unwrap_or(0)
    }

    /// Every request, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.state().seen.clone()
    }

    /// Bytes the object store was asked to send, whole or cut off.
    pub fn served_bytes(&self) -> u64 {
        self.state().served_bytes
    }
}

/// What `open` answers until a test changes it: sharing, mode `on`, a person's own scope
/// written and read.
fn default_policy() -> Policy {
    Policy {
        sharing: true,
        reason: None,
        mode: Some(Mode::On),
        writes: true,
        untrusted: None,
        write: Some("person/1".to_string()),
        read: vec!["person/1".to_string()],
        kept_days: 30,
        limits: Limits::default(),
        allowance_bytes: 10_000_000_000,
        held_bytes: 0,
        manifest: Vec::new(),
        manifest_commit: None,
    }
}

/// An object's name in the store.
fn object_id(scope: &str, address: &Hex32) -> String {
    let scope = Hex32::sha256(scope.as_bytes()).to_string();
    format!("{}-{address}", &scope[..16])
}

fn keep_hint(state: &mut State, address: Hex32, list: Vec<u8>) {
    let lists = state.hints.entry(address).or_default();
    lists.retain(|l| *l != list);
    lists.insert(0, list);
    lists.truncate(blocks::MOST_HINTS_PER_ADDRESS);
}

fn error(status: u16, code: &str, message: &str) -> Response {
    Response::json(
        status,
        &json!({"error": {"code": code, "message": message}}),
    )
}

fn answer(response: Response, pause: Option<Duration>) -> Reply {
    match pause {
        Some(pause) => Reply::Later(pause, response),
        None => Reply::Send(response),
    }
}

/// The route of a path below the org's URL, `v0/build/open` or `v0/results/<key>`.
fn route_of(below: &str) -> Option<&'static str> {
    Some(match below {
        "v0/build/open" => route::OPEN,
        "v0/build/hints/lookup" => route::HINTS_LOOKUP,
        "v0/build/hints" => route::HINTS,
        "v0/build/blocks/lookup" => route::LOOKUP,
        "v0/build/blocks/begin" => route::BEGIN,
        "v0/build/blocks/commit" => route::COMMIT,
        "v0/build/close" => route::CLOSE,
        "v0/build/blocks/report" => route::REPORT,
        "v0/build/blocks/get" => route::GET,
        "v0/build/images" => route::IMAGES,
        "v0/machines" => route::MACHINES,
        _ if below.starts_with("v0/results/") => route::RESULTS,
        _ => return None,
    })
}

fn handle(shared: &Mutex<State>, request: Request) -> Reply {
    let mut state = shared.lock().expect("fake build state");
    if state.unreachable {
        state.dropped.push(request.path.clone());
        return Reply::Close;
    }
    let store_object = request.path.strip_prefix("/store/").map(str::to_string);
    let prefix = format!("/o/{}/", state.org);
    let route: String = match (&store_object, request.path.strip_prefix(&prefix)) {
        (Some(_), _) if request.method == "PUT" => route::STORE_PUT.to_string(),
        (Some(_), _) => route::STORE_GET.to_string(),
        (None, Some(below)) => route_of(below)
            .map(str::to_string)
            .unwrap_or_else(|| request.path.clone()),
        (None, None) => request.path.clone(),
    };
    *state.counts.entry(route.clone()).or_default() += 1;
    state.seen.push(Seen {
        method: request.method.clone(),
        route: route.clone(),
        path: request.path.clone(),
        authorization: request.header("authorization").map(str::to_string),
        signature: request.header("hushrun-signature").map(str::to_string),
        ci: request.header("hushrun-ci").map(str::to_string),
        id_token: request.header("hushrun-id-token").map(str::to_string),
        job_key: request.header("hushrun-job-key").map(str::to_string),
        query: request.query.clone(),
        body: if store_object.is_some() {
            Vec::new()
        } else {
            request.body.clone()
        },
    });
    let pause = state.delays.get(&route).copied();
    if let Some(failure) = state
        .failures
        .iter_mut()
        .find(|f| f.route == route && f.times > 0)
    {
        failure.times -= 1;
        match failure.how {
            How::Status => {}
            How::Cut => {
                let whole = Response::json(200, &json!({"result": null, "pad": "x".repeat(4096)}));
                return Reply::Cut(whole);
            }
            How::NotJson => {
                return answer(
                    Response::bytes(failure.status, "<html>sign in to the network</html>"),
                    pause,
                );
            }
        }
        let mut response = error(failure.status, "injected", "a test asked for this");
        if failure.status == 503 {
            response = error(503, "unavailable", "try again").header("retry-after", "1");
        }
        return answer(response, pause);
    }
    if let Some(object) = store_object {
        return store(&mut state, &request, &object, pause);
    }
    if request.path == "/id-token" {
        return answer(id_token(&mut state, &request), pause);
    }
    if request.path.strip_prefix(&prefix).is_none() {
        return answer(error(404, "not_found", "no such endpoint"), pause);
    }
    // Who calls: the token, else 401, as every org request.
    let token = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .or_else(|| {
            (state.proxy && request.header("authorization").is_none())
                .then_some(FakeBuild::AGENT_TOKEN)
        });
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let id_token = token.is_some_and(|token| {
        state
            .id_tokens
            .iter()
            .any(|(issued, expires)| issued == token && *expires > now)
    });
    let gitlab = token.and_then(|token| {
        state
            .gitlab_tokens
            .iter()
            .find(|(issued, _, expires)| issued == token && *expires > now)
            .map(|(_, job, _)| *job)
    });
    if !id_token
        && gitlab.is_none()
        && !matches!(token, Some(FakeBuild::TOKEN | FakeBuild::AGENT_TOKEN))
    {
        return answer(
            error(401, "unauthorized", "a token this server takes is needed"),
            pause,
        );
    }
    let build = route != route::RESULTS && route != route::MACHINES;
    // B-48: GitLab's ID tokens are for build blocks only.
    if gitlab.is_some() && !build {
        return answer(
            error(
                403,
                "forbidden",
                "GitLab ID tokens are for build blocks only: results from GitLab CI are recorded with an agent token",
            ),
            pause,
        );
    }
    // B-48: in GitLab CI only the job's ID token counts for build blocks.
    let says_gitlab = [
        "hushrun-job-key",
        "hushrun-job-signature",
        "hushrun-id-token",
    ]
    .iter()
    .any(|name| request.header(name).is_some());
    if build && gitlab.is_none() && !id_token && says_gitlab {
        return answer(
            error(
                403,
                "forbidden",
                "in GitLab CI only the job's ID token counts for build blocks",
            ),
            pause,
        );
    }
    // B-49: a gitlab.com job proves it is the job, `open` first; builds answer 404 for an org
    // that doesn't share before any of it.
    if let Some(job) = gitlab.filter(|_| build && state.sharing) {
        let org = state.org.clone();
        if let Err(refused) = prove_job(&mut state, &request, &route, &org, job) {
            return answer(refused, pause);
        }
    }
    let response = match route.as_str() {
        route::RESULTS => {
            let response = Response::json(200, &json!({"result": null}));
            if state.sharing {
                response.header("Hushrun-Build", "on")
            } else {
                response
            }
        }
        route::MACHINES => Response::json(201, &json!({})),
        _ if !state.sharing => error(404, "not_found", "no such endpoint"),
        _ if request.method != "POST" => error(405, "method_not_allowed", "POST only"),
        route::OPEN => match serde_json::from_slice::<OpenRequest>(&request.body) {
            Ok(open) if state.unknown_kinds.contains(&open.kind) => {
                error(400, "invalid", "unknown kind")
            }
            Ok(open) => {
                let mut policy = state.policy.clone();
                (policy.manifest, policy.manifest_commit) = manifest_for(&state.manifests, &open);
                state.opens.push(open);
                Response::json(200, &serde_json::to_value(&policy).expect("json"))
            }
            Err(err) => invalid(err),
        },
        route::HINTS_LOOKUP => match serde_json::from_slice::<HintsLookupRequest>(&request.body) {
            Ok(ask) if ask.addresses.len() > blocks::MOST_LOOKUP => too_many(),
            Ok(ask) => {
                let hints = ask
                    .addresses
                    .iter()
                    .filter_map(|address| {
                        let lists = state.hints.get(address)?;
                        Some(FoundHints {
                            address: *address,
                            lists: lists.iter().cloned().map(Base64).collect(),
                        })
                    })
                    .collect();
                to_json(&HintsLookupResponse { hints })
            }
            Err(err) => invalid(err),
        },
        route::HINTS => match serde_json::from_slice::<HintsRequest>(&request.body) {
            Ok(sent) if sent.hints.len() > blocks::MOST_HINTS_SENT => too_many(),
            // Hints go into the caller's own scope: a caller that writes nowhere keeps none.
            Ok(_) if !state.policy.writes => to_json(&HintsResponse { stored: 0 }),
            Ok(sent) => {
                let stored = sent.hints.len() as u32;
                for hint in sent.hints {
                    keep_hint(&mut state, hint.address, hint.list.0);
                }
                to_json(&HintsResponse { stored })
            }
            Err(err) => invalid(err),
        },
        route::GET => match serde_json::from_slice::<GetRequest>(&request.body) {
            Ok(ask) => get(&mut state, &ask),
            Err(err) => invalid(err),
        },
        route::LOOKUP => match serde_json::from_slice::<LookupRequest>(&request.body) {
            Ok(ask) if ask.addresses.len() > blocks::MOST_LOOKUP => too_many(),
            Ok(ask) => lookup(&mut state, &ask),
            Err(err) => invalid(err),
        },
        route::BEGIN => match serde_json::from_slice::<BeginRequest>(&request.body) {
            Ok(ask) if ask.blocks.len() > blocks::MOST_BEGIN => too_many(),
            Ok(ask) => match request.header("hushrun-signature") {
                // CI's ID tokens never sign: a gitlab.com job's key signed the whole request.
                None if id_token || gitlab.is_some() => begin(&mut state, ask, None),
                None => error(401, "machine_required", "a machine's signature is needed"),
                Some(signature) => {
                    let machine = signature.split_whitespace().next().map(str::to_string);
                    begin(&mut state, ask, machine)
                }
            },
            Err(err) => invalid(err),
        },
        route::COMMIT => match serde_json::from_slice::<CommitRequest>(&request.body) {
            Ok(ask) if ask.addresses.len() > blocks::MOST_BEGIN => too_many(),
            Ok(ask) => commit(&mut state, &ask),
            Err(err) => invalid(err),
        },
        route::CLOSE => match serde_json::from_slice::<CloseRequest>(&request.body) {
            Ok(close) if close.manifest.len() > blocks::MOST_MANIFEST => too_many(),
            Ok(close) => {
                // Sent again with the same run, it counts once.
                if !state.closes.iter().any(|c| c.run == close.run) {
                    // The manifest is kept for the repository, check and platform, unless the
                    // one kept is of the same commit and has more than twice its entries (the
                    // contract's 7 days aside): a newer commit's manifest replaces it however
                    // small, as the server's keep rule does. An empty one (a check that compiles
                    // nothing) is kept, with its commit, only where none with entries is: it says
                    // the check was built at that commit (B-75), and never hides a build's blocks.
                    let kept = state.manifests.iter().rposition(|k| {
                        k.repository == close.repository
                            && k.check == close.check
                            && k.platform.as_deref() == Some(close.platform.as_str())
                            && k.kind.as_deref() == Some(close.kind.as_str())
                    });
                    let smaller = kept.is_some_and(|i| {
                        state.manifests[i].commit == close.commit
                            && close.manifest.len() * 2 < state.manifests[i].pairs.len()
                    });
                    let keeps = !close.manifest.is_empty()
                        || kept.is_none_or(|i| state.manifests[i].pairs.is_empty());
                    if !smaller && keeps {
                        if let Some(i) = kept {
                            state.manifests.remove(i);
                        }
                        state.manifests.push(Kept {
                            repository: close.repository.clone(),
                            check: close.check,
                            platform: Some(close.platform.clone()),
                            kind: Some(close.kind.clone()),
                            pairs: close.manifest.clone(),
                            commit: close.commit.clone(),
                        });
                    }
                    state.closes.push(close);
                }
                Response::json(200, &json!({}))
            }
            Err(err) => invalid(err),
        },
        route::REPORT => match serde_json::from_slice::<ReportRequest>(&request.body) {
            Ok(report) if !state.policy.read.contains(&report.scope) => {
                error(403, "forbidden", "a scope the caller doesn't read")
            }
            Ok(report) => {
                state.reports.push(report);
                Response::json(200, &json!({}))
            }
            Err(err) => invalid(err),
        },
        route::IMAGES => match serde_json::from_slice::<PublishRequest>(&request.body) {
            Ok(ask) => publish(&mut state, ask),
            Err(err) => invalid(err),
        },
        _ => error(404, "not_found", "no such endpoint"),
    };
    answer(response, pause)
}

/// B-70: a publish, as registry-v0 §3 answers it, without reading layers (the fake holds no
/// packs): forced answers first; then `stale` when `previous` isn't the moving tag's image,
/// `not_newer` when a newer run moved it; else the moving tag goes to the store's image (the one
/// sent, or the one published of this store before: the fixed tag never moves), whose layers are
/// those its manifest names (one changed when the layers are corrupt).
fn publish(state: &mut State, ask: PublishRequest) -> Response {
    let registry = &mut state.registry;
    registry.publishes.push(ask.clone());
    if !registry.forced.is_empty() {
        let (status, body) = registry.forced.remove(0);
        return Response::json(status, &body);
    }
    let digest = format!("sha256:{}", Hex32::sha256(&ask.image.0));
    if ask.previous != registry.latest {
        return Response::json(
            409,
            &json!({"error": {"code": "stale", "message": "the moving tag moved"}, "current": {"digest": registry.latest}}),
        );
    }
    if registry.newer {
        return error(409, "not_newer", "a newer run moved the moving tag");
    }
    let named: Vec<(String, u64)> = serde_json::from_slice::<Value>(&ask.image.0)
        .ok()
        .and_then(|m| m["layers"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|l| {
            (
                l["digest"].as_str().unwrap_or_default().to_string(),
                l["size"].as_u64().unwrap_or_default(),
            )
        })
        .collect();
    registry.layers.entry(digest.clone()).or_insert(named);
    let image = registry
        .fixed
        .entry(ask.manifest)
        .or_insert_with(|| digest.clone())
        .clone();
    let word = if registry.latest.as_deref() == Some(image.as_str()) {
        "unchanged"
    } else {
        "published"
    };
    let previous = registry.latest.replace(image.clone());
    let mut layers = registry.layers.get(&image).cloned().unwrap_or_default();
    if registry.corrupt
        && let Some(first) = layers.first_mut()
    {
        first.0 = format!("sha256:{}", Hex32([0xee; 32]));
    }
    let host = state
        .origin
        .split_once("://")
        .map_or(state.origin.as_str(), |(_, rest)| rest)
        .to_string();
    Response::json(
        200,
        &json!({
            "state": word,
            "digest": image,
            "previous": previous,
            "image": format!("{host}/{}/shop", state.org),
            "tags": {
                "fixed": blocks::image::fixed_tag(&ask.platform, &ask.manifest.to_string()),
                "latest": blocks::image::latest_tag(&ask.platform),
            },
            "layers": layers.iter().map(|(d, s)| json!({"digest": d, "size": s})).collect::<Vec<_>>(),
        }),
    )
}

/// B-49: a gitlab.com job's request, checked as the backend checks it: its key and signature over
/// [`blocks::job_message`], the job bound on its first `open`, another key withdrawing it.
fn prove_job(
    state: &mut State,
    request: &Request,
    route: &str,
    org: &str,
    job: i64,
) -> Result<(), Response> {
    let (Some(key), Some(signature)) = (
        request.header("hushrun-job-key"),
        request.header("hushrun-job-signature"),
    ) else {
        return Err(error(
            401,
            "job_key_required",
            "a gitlab.com job's build requests carry its key and signature",
        ));
    };
    let message = blocks::job_message("POST", &request.path, org, job, &request.body);
    let verified = hushrun_core::signers::PublicKey::parse(key)
        .ok()
        .zip(
            base64::engine::general_purpose::STANDARD
                .decode(signature.trim())
                .ok(),
        )
        .is_some_and(|(public, signature)| {
            hushrun_attest::keys::verify_signature(&public, message.as_bytes(), &signature)
        });
    if !verified {
        return Err(error(
            401,
            "invalid_job_signature",
            "the job's signature doesn't verify by its key",
        ));
    }
    if route == route::OPEN && !state.gitlab_jobs.contains_key(&job) {
        state.gitlab_jobs.insert(
            job,
            GitlabJob {
                key: key.to_string(),
                withdrawn: false,
                signed: BTreeMap::new(),
            },
        );
    }
    let Some(bound) = state.gitlab_jobs.get_mut(&job) else {
        return Err(error(403, "job_not_opened", "open first"));
    };
    if bound.key != key {
        bound.withdrawn = true;
    }
    if bound.withdrawn {
        return Err(error(403, "job_withdrawn", "the job was withdrawn"));
    }
    *bound.signed.entry(route.to_string()).or_default() += 1;
    Ok(())
}

fn to_json<T: serde::Serialize>(value: &T) -> Response {
    Response::json(200, &serde_json::to_value(value).expect("json"))
}

fn invalid(err: serde_json::Error) -> Response {
    error(400, "invalid", &err.to_string())
}

fn too_many() -> Response {
    error(400, "invalid", "too many in one request")
}

/// The object store: `PUT` keeps the bytes unless some are there (412), `GET` serves them.
fn store(state: &mut State, request: &Request, object: &str, pause: Option<Duration>) -> Reply {
    match request.method.as_str() {
        "PUT" => {
            // A link works for as long as it said: a PUT on one that expired is refused.
            let expired = state.blocks.iter().any(|b| {
                b.object == object && b.link_expires.is_some_and(|until| until <= Instant::now())
            });
            if expired {
                return answer(Response::new(403), pause);
            }
            if state.objects.contains_key(object) {
                return answer(Response::new(412), pause);
            }
            state
                .objects
                .insert(object.to_string(), request.body.clone());
            answer(Response::new(200), pause)
        }
        "GET" if state.store_refusal.is_some() => {
            let (status, body) = state.store_refusal.clone().unwrap_or_default();
            answer(
                Response::bytes(status, body).header("content-type", "text/plain"),
                pause,
            )
        }
        "GET" => match state.objects.get(object) {
            Some(bytes) => {
                state.served_bytes += bytes.len() as u64;
                let response = Response::bytes(200, bytes.clone());
                match state.store_link.rate() {
                    0 => answer(response, pause),
                    // Held to a rate, it answers at once: the link is the delay.
                    _ => Reply::Slow(state.store_link.clone(), response),
                }
            }
            None => answer(Response::new(404), pause),
        },
        _ => answer(Response::new(405), pause),
    }
}

fn link(origin: &str, method: &str, object: &str, seconds: u32) -> Link {
    Link {
        method: method.to_string(),
        url: format!("{origin}/store/{object}"),
        headers: BTreeMap::new(),
        expires_in_seconds: seconds,
    }
}

/// \[ADR 0202\] The pack a lookup with `fetch` would link to, sent by the server.
fn get(state: &mut State, ask: &GetRequest) -> Response {
    let read = state.policy.read.clone();
    let best = read.iter().find_map(|scope| {
        state.blocks.iter().position(|b| {
            b.address == ask.address
                && b.scope == *scope
                && b.served
                && b.state == BlockState::Stored
        })
    });
    let bytes = best
        .filter(|_| !state.suspended.contains(&ask.address))
        .and_then(|index| state.objects.get(&state.blocks[index].object).cloned());
    match bytes {
        Some(bytes) => {
            state.served_bytes += bytes.len() as u64;
            Response::bytes(200, bytes)
        }
        None => error(
            404,
            blocks::NOT_SERVED,
            "no block of that address is served",
        ),
    }
}

fn lookup(state: &mut State, ask: &LookupRequest) -> Response {
    let mut found = Vec::new();
    let mut suspended = Vec::new();
    let read = state.policy.read.clone();
    let origin = state.origin.clone();
    for address in &ask.addresses {
        let best = read.iter().find_map(|scope| {
            state.blocks.iter().position(|b| {
                b.address == *address
                    && b.scope == *scope
                    && b.served
                    && b.state == BlockState::Stored
            })
        });
        let Some(index) = best else { continue };
        if state.suspended.contains(address) {
            suspended.push(*address);
            continue;
        }
        let block = &mut state.blocks[index];
        block.uses += 1;
        found.push(Found {
            address: *address,
            scope: block.scope.clone(),
            bytes: block.bytes,
            pack_sha256: block.pack_sha256,
            outputs: block.outputs,
            cost_ms: block.cost_ms,
            class: block.class,
            mine: ask.machine.is_some() && ask.machine == block.machine,
            get: ask
                .fetch
                .then(|| link(&origin, "GET", &block.object, GET_SECONDS)),
        });
    }
    to_json(&LookupResponse { found, suspended })
}

fn take_forced(forced: &mut [Forced], address: &Hex32) -> Option<Value> {
    let entry = forced
        .iter_mut()
        .find(|f| f.address == *address && f.times > 0)?;
    entry.times -= 1;
    Some(entry.answer.clone())
}

fn begin(state: &mut State, ask: BeginRequest, machine: Option<String>) -> Response {
    state.begins.push(ask.clone());
    let origin = state.origin.clone();
    let write = state.policy.write.clone();
    let read = state.policy.read.clone();
    let mut answers = Vec::new();
    for sent in &ask.blocks {
        let refused = |reason: &str| json!({"answer": "refused", "reason": reason});
        let refuse_all = match &mut state.refuse_begins {
            Some((reason, left)) if *left > 0 => {
                *left -= 1;
                Some(reason.clone())
            }
            _ => None,
        };
        let answer = if let Some(reason) = refuse_all {
            refused(&reason)
        } else if let Some(forced) = take_forced(&mut state.forced_begin, &sent.address) {
            forced
        } else if let Some(write) = write.as_deref().filter(|_| state.policy.writes) {
            let held = read.iter().find_map(|scope| {
                state.blocks.iter().find(|b| {
                    b.address == sent.address
                        && b.scope == *scope
                        && b.served
                        && b.state == BlockState::Stored
                })
            });
            if sent.bytes > blocks::MOST_PACK_BYTES {
                refused("too_large")
            } else if sent.class == Class::Unknown {
                refused("unsupported")
            } else if state.suspended.contains(&sent.address)
                || sent
                    .hint_address
                    .is_some_and(|hint| state.suspended.contains(&hint))
            {
                refused("suspended")
            } else if let Some(held) = held {
                if held.outputs == sent.outputs {
                    json!({"answer": "have", "scope": held.scope})
                } else {
                    refused("differs")
                }
            } else {
                let now = Instant::now();
                let row = state
                    .blocks
                    .iter_mut()
                    .find(|b| b.address == sent.address && b.scope == write);
                match row {
                    Some(row) if row.state == BlockState::Stored => {
                        json!({"answer": "have", "scope": write})
                    }
                    Some(row) => {
                        let same = row.bytes == sent.bytes && row.pack_sha256 == sent.pack_sha256;
                        let live = row.link_expires.is_some_and(|until| until > now);
                        if same || !live {
                            // The same upload retried gets a new link; another pack takes the
                            // row over once the last link has expired.
                            row.bytes = sent.bytes;
                            row.pack_sha256 = sent.pack_sha256;
                            row.outputs = sent.outputs;
                            row.cost_ms = sent.cost_ms;
                            row.class = sent.class;
                            row.machine = machine.clone();
                            row.links += 1;
                            row.link_expires =
                                Some(now + Duration::from_secs(u64::from(PUT_SECONDS)));
                            put_answer(&origin, row)
                        } else {
                            refused("busy")
                        }
                    }
                    None => {
                        let mut row = Block {
                            address: sent.address,
                            scope: write.to_string(),
                            hint_address: sent.hint_address,
                            bytes: sent.bytes,
                            pack_sha256: sent.pack_sha256,
                            outputs: sent.outputs,
                            cost_ms: sent.cost_ms,
                            class: sent.class,
                            state: BlockState::Uploading,
                            machine: machine.clone(),
                            links: 1,
                            served: true,
                            uses: 0,
                            object: object_id(write, &sent.address),
                            link_expires: Some(now + Duration::from_secs(u64::from(PUT_SECONDS))),
                        };
                        let answer = put_answer(&origin, &mut row);
                        state.blocks.push(row);
                        answer
                    }
                }
            }
        } else {
            refused("no_scope")
        };
        let mut entry = json!({"address": sent.address});
        if let (Some(entry), Some(members)) = (entry.as_object_mut(), answer.as_object()) {
            entry.extend(members.clone());
        }
        answers.push(entry);
    }
    Response::json(200, &json!({"blocks": answers}))
}

fn put_answer(origin: &str, row: &mut Block) -> Value {
    let mut put = link(origin, "PUT", &row.object, PUT_SECONDS);
    put.headers
        .insert("content-length".to_string(), row.bytes.to_string());
    put.headers
        .insert("if-none-match".to_string(), "*".to_string());
    put.headers.insert(
        "x-amz-checksum-sha256".to_string(),
        base64::engine::general_purpose::STANDARD.encode(row.pack_sha256.0),
    );
    json!({"answer": "put", "link": put})
}

fn commit(state: &mut State, ask: &CommitRequest) -> Response {
    let write = state.policy.write.clone().unwrap_or_default();
    let mut answers = Vec::new();
    for address in &ask.addresses {
        let word = if let Some(forced) = take_forced(&mut state.forced_commit, address) {
            forced
        } else {
            let objects = &state.objects;
            match state
                .blocks
                .iter_mut()
                .find(|b| b.address == *address && b.scope == write)
            {
                None => json!("gone"),
                Some(row) if row.state == BlockState::Stored => json!("stored"),
                Some(row) => match objects.get(&row.object) {
                    None => json!("missing"),
                    Some(bytes)
                        if bytes.len() as u64 == row.bytes
                            && Hex32::sha256(bytes) == row.pack_sha256 =>
                    {
                        row.state = BlockState::Stored;
                        json!("stored")
                    }
                    Some(_) => json!("differs"),
                },
            }
        };
        answers.push(json!({"address": address, "state": word}));
    }
    Response::json(200, &json!({"blocks": answers}))
}

/// `GET /id-token?audience=…`: a JWT-shaped token whose payload holds its `exp`.
fn id_token(state: &mut State, request: &Request) -> Response {
    let bearer = format!("Bearer {}", FakeBuild::ID_TOKEN_REQUEST);
    if request.header("authorization") != Some(bearer.as_str()) {
        return error(401, "unauthorized", "the request token is needed");
    }
    let audience = request.query("audience").unwrap_or_default().to_string();
    state.audiences.push(audience);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let exp = now + state.id_token_seconds;
    let n = state.id_tokens.len();
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(json!({"exp": exp, "n": n}).to_string());
    let token = format!("eyJhbGciOiJub25lIn0.{payload}.c2ln");
    state.id_tokens.push((token.clone(), exp));
    Response::json(200, &json!({"count": 1, "value": token}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hushrun_core::blocks::{Answer, BeginBlock, BeginResponse, CommitResponse, CommitState};
    use std::io::{Read, Write};
    use std::net::TcpStream;

    /// One request to the fake: the status, the headers' text and the body.
    fn call(
        fake: &FakeBuild,
        method: &str,
        url: &str,
        body: &[u8],
        extra: &[(&str, &str)],
    ) -> (u16, String, Vec<u8>) {
        let path = url.strip_prefix(&fake.origin()).expect("the fake's URL");
        let mut stream = TcpStream::connect(fake.server.addr()).unwrap();
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nhost: h\r\ncontent-length: {}\r\n",
            body.len()
        );
        for (name, value) in extra {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let split = answer
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a head");
        let head = String::from_utf8_lossy(&answer[..split]).into_owned();
        let status = head[9..12].parse().unwrap();
        (status, head, answer[split + 4..].to_vec())
    }

    fn post(fake: &FakeBuild, route: &str, body: &Value) -> (u16, Value) {
        let bearer = format!("Bearer {}", FakeBuild::TOKEN);
        let (status, _, body) = call(
            fake,
            "POST",
            &format!("{}/v0/build/{route}", fake.url()),
            &serde_json::to_vec(body).unwrap(),
            &[
                ("authorization", &bearer),
                ("hushrun-signature", "sha256:abc c2ln"),
            ],
        );
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    fn address(n: u8) -> Hex32 {
        Hex32([n; 32])
    }

    // covers: B-75
    // As the server keeps them: within one commit the larger manifest stays (a smaller one under
    // half of it is a part build); a newer commit's manifest replaces it however small.
    #[test]
    fn the_kept_manifest_is_the_larger_only_within_one_commit() {
        let fake = FakeBuild::start();
        let check = address(1);
        let close = |commit: &str, n: u8| {
            let mut run = [0u8; 32];
            run[0] = fake.closes().len() as u8 + 1;
            let pairs: Vec<Pair> = (0..n)
                .map(|i| Pair(address(100 + i), address(150 + i)))
                .collect();
            let body = json!({
                "kind": "rustc/1",
                "run": Hex32(run),
                "repository": "github.com/acme/shop",
                "check": check,
                "platform": "aarch64-apple-darwin",
                "commit": commit,
                "manifest": pairs,
            });
            assert_eq!(post(&fake, "close", &body).0, 200);
        };
        let kept = || {
            let body = json!({
                "kind": "rustc/1",
                "repository": "github.com/acme/shop",
                "check": check,
                "platform": "aarch64-apple-darwin",
            });
            let policy: Policy = serde_json::from_value(post(&fake, "open", &body).1).unwrap();
            (policy.manifest.len(), policy.manifest_commit)
        };
        let (one, two) = ("a".repeat(40), "b".repeat(40));
        close(&one, 10);
        close(&one, 4);
        assert_eq!(kept(), (10, Some(one.clone())));
        close(&two, 4);
        assert_eq!(kept(), (4, Some(two)));
    }

    // covers: B-30, B-36
    #[test]
    fn open_answers_the_named_checks_manifest_or_the_repositorys_newest() {
        let fake = FakeBuild::start();
        let close = |check: Option<Hex32>, repository: &str, pairs: Vec<Pair>| {
            let mut run = [0u8; 32];
            run[0] = fake.closes().len() as u8;
            let body = json!({
                "kind": "rustc/1",
                "run": Hex32(run),
                "repository": repository,
                "check": check,
                "platform": "aarch64-apple-darwin",
                "manifest": pairs,
            });
            assert_eq!(post(&fake, "close", &body).0, 200);
        };
        let open = |check: Option<Hex32>, repository: &str| {
            let body = json!({
                "kind": "rustc/1",
                "repository": repository,
                "check": check,
                "platform": "aarch64-apple-darwin",
            });
            let (status, policy) = post(&fake, "open", &body);
            assert_eq!(status, 200);
            serde_json::from_value::<Policy>(policy).unwrap().manifest
        };
        let shop = "github.com/acme/shop";
        let (build, test) = (address(1), address(2));
        let one = vec![Pair(address(10), address(11))];
        let two = vec![Pair(address(20), address(21))];
        close(Some(build), shop, one.clone());
        close(Some(test), shop, two.clone());
        // A check gets its own manifest, never another check's.
        assert_eq!(open(Some(build), shop), one);
        assert_eq!(open(Some(test), shop), two);
        assert_eq!(open(Some(address(3)), shop), Vec::new());
        // No check: the repository's newest.
        assert_eq!(open(None, shop), two);
        // Another repository's: none.
        assert_eq!(open(None, "github.com/acme/other"), Vec::new());
        assert_eq!(open(Some(build), "github.com/acme/other"), Vec::new());
        // A seeded manifest under no check answers only an `open` naming none.
        fake.set_manifest(one.clone());
        assert_eq!(open(None, "github.com/acme/other"), one);
        assert_eq!(open(Some(address(3)), shop), Vec::new());
    }

    #[test]
    fn open_and_the_header_follow_the_switch() {
        let fake = FakeBuild::start();
        let bearer = format!("Bearer {}", FakeBuild::TOKEN);
        let results = format!("{}/v0/results/{}", fake.url(), address(1));
        let (status, head, _) = call(&fake, "GET", &results, b"", &[("authorization", &bearer)]);
        assert_eq!(status, 200);
        assert!(
            head.to_ascii_lowercase().contains("hushrun-build: on"),
            "{head}"
        );
        let open = json!({"kind": "rustc/1", "platform": "aarch64-apple-darwin"});
        let (status, policy) = post(&fake, "open", &open);
        assert_eq!(status, 200);
        let policy: Policy = serde_json::from_value(policy).unwrap();
        assert!(policy.sharing && policy.mode == Some(Mode::On));
        assert_eq!(fake.opens().len(), 1);

        fake.set_sharing(false);
        let (_, head, _) = call(&fake, "GET", &results, b"", &[("authorization", &bearer)]);
        assert!(
            !head.to_ascii_lowercase().contains("hushrun-build"),
            "{head}"
        );
        let (status, body) = post(&fake, "open", &open);
        assert_eq!(status, 404);
        assert_eq!(body["error"]["code"], "not_found");
        // Without the token: 401.
        let (status, _, _) = call(
            &fake,
            "POST",
            &format!("{}/v0/build/open", fake.url()),
            b"{}",
            &[],
        );
        assert_eq!(status, 401);
    }

    #[test]
    fn a_block_goes_up_and_is_served() {
        let fake = FakeBuild::start();
        let pack = b"a sealed pack".to_vec();
        let block = BeginBlock {
            address: address(2),
            hint_address: Some(address(3)),
            bytes: pack.len() as u64,
            pack_sha256: Hex32::sha256(&pack),
            outputs: address(4),
            class: Class::Library,
            cost_ms: 1200,
        };
        let ask = json!({"kind": "rustc/1", "blocks": [block]});
        let (status, answer) = post(&fake, "blocks/begin", &ask);
        assert_eq!(status, 200, "{answer}");
        let answer: BeginResponse = serde_json::from_value(answer).unwrap();
        let Answer::Put { link } = &answer.blocks[0].answer else {
            panic!("{answer:?}");
        };
        assert_eq!(link.headers["if-none-match"], "*");
        let (status, _, _) = call(&fake, "PUT", &link.url, &pack, &[]);
        assert_eq!(status, 200);
        let (status, _, _) = call(&fake, "PUT", &link.url, &pack, &[]);
        assert_eq!(status, 412, "already there");
        let commit = json!({"kind": "rustc/1", "addresses": [address(2)]});
        let (_, answer) = post(&fake, "blocks/commit", &commit);
        let answer: CommitResponse = serde_json::from_value(answer).unwrap();
        assert_eq!(answer.blocks[0].state, CommitState::Stored);
        assert_eq!(
            fake.block(address(2)).unwrap().machine.as_deref(),
            Some("sha256:abc")
        );

        let lookup = json!({"kind": "rustc/1", "addresses": [address(2), address(9)], "fetch": true, "machine": "sha256:abc"});
        let (_, answer) = post(&fake, "blocks/lookup", &lookup);
        let answer: LookupResponse = serde_json::from_value(answer).unwrap();
        assert_eq!(answer.found.len(), 1);
        let found = &answer.found[0];
        assert!(found.mine && found.outputs == address(4));
        let (status, _, bytes) = call(&fake, "GET", &found.get.as_ref().unwrap().url, b"", &[]);
        assert_eq!((status, bytes), (200, pack));

        // Again: `have`. Withdrawn: not served, and `begin` makes a new upload of it.
        let (_, answer) = post(&fake, "blocks/begin", &ask);
        assert_eq!(answer["blocks"][0]["answer"], "have");
        fake.withdraw(address(2));
        let (_, answer) = post(&fake, "blocks/lookup", &lookup);
        assert_eq!(answer["found"], json!([]));
        // Unsigned: refused.
        let bearer = format!("Bearer {}", FakeBuild::TOKEN);
        let (status, _, body) = call(
            &fake,
            "POST",
            &format!("{}/v0/build/blocks/begin", fake.url()),
            &serde_json::to_vec(&ask).unwrap(),
            &[("authorization", &bearer)],
        );
        assert_eq!(status, 401, "{}", String::from_utf8_lossy(&body));
    }

    #[test]
    fn forced_answers_come_back_as_given() {
        let fake = FakeBuild::start();
        fake.force_begin(address(5), json!({"answer": "later"}), 1);
        fake.force_begin(
            address(6),
            json!({"answer": "refused", "reason": "new_word"}),
            1,
        );
        fake.force_commit(address(5), "pending", 1);
        let block = |n| BeginBlock {
            address: address(n),
            hint_address: None,
            bytes: 10,
            pack_sha256: address(7),
            outputs: address(8),
            class: Class::Library,
            cost_ms: 1,
        };
        let ask = json!({"kind": "rustc/1", "blocks": [block(5), block(6)]});
        let (_, answer) = post(&fake, "blocks/begin", &ask);
        let answer: BeginResponse = serde_json::from_value(answer).unwrap();
        assert_eq!(answer.blocks[0].answer, Answer::Unknown);
        assert_eq!(
            answer.blocks[1].answer,
            Answer::Refused {
                reason: blocks::Refusal::Unknown
            }
        );
        let (_, answer) = post(
            &fake,
            "blocks/commit",
            &json!({"kind": "rustc/1", "addresses": [address(5)]}),
        );
        let answer: CommitResponse = serde_json::from_value(answer).unwrap();
        assert_eq!(answer.blocks[0].state, CommitState::Unknown);
        // Used up: the protocol's answer again.
        let (_, answer) = post(&fake, "blocks/begin", &ask);
        assert_eq!(answer["blocks"][0]["answer"], "put");

        fake.fail(route::OPEN, 503, 1);
        let open = json!({"kind": "rustc/1", "platform": "x"});
        assert_eq!(post(&fake, "open", &open).0, 503);
        assert_eq!(post(&fake, "open", &open).0, 200);
        assert_eq!(fake.count(route::OPEN), 2);
    }

    #[test]
    fn a_throttled_store_sends_no_faster_than_its_rate() {
        let fake = FakeBuild::start();
        let pack = vec![7u8; 64 * 1024];
        fake.put_block(
            address(1),
            "person/1",
            &pack,
            address(2),
            10,
            Class::Library,
        );
        let lookup = json!({"kind": "rustc/1", "addresses": [address(1)], "fetch": true});
        let (_, answer) = post(&fake, "blocks/lookup", &lookup);
        let url = answer["found"][0]["get"]["url"]
            .as_str()
            .unwrap()
            .to_string();

        let started = Instant::now();
        let (_, _, bytes) = call(&fake, "GET", &url, b"", &[]);
        let fast = started.elapsed();
        assert_eq!(bytes.len(), pack.len());

        // 256 KiB a second: 64 KiB take at least a quarter of a second.
        fake.throttle_store(256 * 1024);
        let started = Instant::now();
        let (_, _, bytes) = call(&fake, "GET", &url, b"", &[]);
        let slow = started.elapsed();
        assert_eq!(bytes.len(), pack.len());
        assert!(slow >= Duration::from_millis(200), "{slow:?}");
        assert!(slow > fast, "{slow:?} {fast:?}");
        assert_eq!(fake.served_bytes(), 2 * pack.len() as u64);

        // Uploads too.
        let block = BeginBlock {
            address: address(3),
            hint_address: None,
            bytes: pack.len() as u64,
            pack_sha256: Hex32::sha256(&pack),
            outputs: address(4),
            class: Class::Library,
            cost_ms: 1,
        };
        let (_, answer) = post(
            &fake,
            "blocks/begin",
            &json!({"kind": "rustc/1", "blocks": [block]}),
        );
        let put = answer["blocks"][0]["link"]["url"]
            .as_str()
            .unwrap()
            .to_string();
        let started = Instant::now();
        let (status, _, _) = call(&fake, "PUT", &put, &pack, &[]);
        assert_eq!(status, 200);
        assert!(started.elapsed() >= Duration::from_millis(200));
        // The hushrun token never goes to the object store.
        assert!(
            fake.seen()
                .iter()
                .filter(|s| s.route.starts_with("store"))
                .all(|s| s.authorization.is_none())
        );
    }

    #[test]
    fn a_throttled_store_is_one_link_that_downloads_at_once_share() {
        // Per connection, four downloads at once would each get the whole rate and end in the
        // time one takes. On one link they share it: together they take four times as long.
        let fake = FakeBuild::start();
        let pack = vec![7u8; 64 * 1024];
        let urls: Vec<String> = (1..=4)
            .map(|n| {
                fake.put_block(
                    address(n),
                    "person/1",
                    &pack,
                    address(n + 10),
                    10,
                    Class::Library,
                );
                let lookup = json!({"kind": "rustc/1", "addresses": [address(n)], "fetch": true});
                let (_, answer) = post(&fake, "blocks/lookup", &lookup);
                answer["found"][0]["get"]["url"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        // 512 KiB a second: one pack alone takes an eighth of a second, four take half of one.
        fake.throttle_store(512 * 1024);
        let started = Instant::now();
        let pack = &pack;
        std::thread::scope(|scope| {
            for url in &urls {
                let fake = &fake;
                scope.spawn(move || {
                    let (_, _, bytes) = call(fake, "GET", url, b"", &[]);
                    assert_eq!(bytes.len(), pack.len());
                });
            }
        });
        let together = started.elapsed();
        assert!(together >= Duration::from_millis(450), "{together:?}");
    }
}
