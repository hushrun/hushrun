//! A fake results server: `hushrun-results/v0` (spec C-12) for one org, at
//! `http://127.0.0.1:<port>/o/acme`, as `hushrun run NAME -- COMMAND` and `hushrun repository
//! usage` talk to it. It answers lookups, records and \[ADR 0032\] the org's usage, takes one
//! token, and answers what a test injects instead, such as the 402 `quota_exceeded` of a record
//! the org's plan doesn't allow ([`quota_exceeded`]). \[ADR 0046\] Given an agent's key
//! ([`FakeResults::agent_string`]), it takes that agent's token too, and as hushrun cloud does,
//! records its results only signed by that key. It keeps each request whole, for tests that look
//! at everything that left a process ([`FakeResults::raw_requests`]). \[ADR 0052\] Told to, it
//! answers a lookup without a token as a repository's CI, as hushrun cloud does for a public
//! repository of its open-source program ([`FakeResults::answer_without_a_token`]). \[ADR 0069\]
//! It keeps a run's test files' results with it (`POST {base}/v0/runs/{key}`), answers the batch
//! lookup and a check's reuse state as hushrun cloud does (results-v0 §3), or, told to, answers
//! them 404 as a server from before them does ([`FakeResults::forget_units`]). What it recorded
//! can be put back as it stood ([`FakeResults::recorded_so_far`], [`FakeResults::go_back_to`]),
//! for tests that run two machines against the same server. \[C-38\] It keeps hints as results-v0
//! has them (`PUT {base}/v0/units/hints/{sha256}`, `POST {base}/v0/units/hints/lookup`): opaque
//! bytes at a place, the same bytes twice kept once, the newest 3 for an address and system; or,
//! told to, answers both 404 or 405 as a server from before them does
//! ([`FakeResults::forget_hints`]). \[ADR 0188\] It holds repositories by id and moves one as
//! `POST {base}/v0/repositories:move` asks, for [`FakeResults::TOKEN`] alone, an owner's or an
//! admin's: 200 with how long the old id leads to the new one, 403 for any other caller, 404 for an
//! id it doesn't hold, 409 for one it holds already; and the same move asked again, 200 again
//! ([`FakeResults::hold_repository`], [`FakeResults::moves`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use base64::Engine as _;
use hushrun_attest::SigningKey;
use hushrun_core::agent::AgentString;
use hushrun_core::digest::Digest;
use hushrun_core::signers::PublicKey;
use serde_json::{Value, json};

use crate::http::{Reply, Request, Response, Server};

/// A request the fake received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub method: String,
    /// The path below the org's URL, such as `v0/results/<key>`, or the whole path when it
    /// isn't below it.
    pub path: String,
    pub authorization: Option<String>,
}

struct Injected {
    method: String,
    path: String,
    status: u16,
    body: Value,
    times: usize,
}

#[derive(Default)]
struct State {
    /// By run key, oldest first.
    results: BTreeMap<String, Vec<Value>>,
    /// What `GET {base}/v0/usage` answers; `None`: 404, a server that doesn't report usage.
    usage: Option<Value>,
    /// The `free` of that answer; `None` leaves it as it is.
    free: Option<Value>,
    /// The repositories whose CI reuses only CI's results.
    ci_only: Vec<String>,
    /// \[ADR 0210\] What is in watch mode: a repository, or `None` for the whole org.
    watch: Vec<Option<String>>,
    /// Who a lookup says recorded a result, as a server does; `None` leaves it out.
    recorded_by: Option<String>,
    /// It answers a lookup as a server from before `?job=` does: the newest for the key.
    ignores_job: bool,
    injected: Vec<Injected>,
    seen: Vec<Seen>,
    /// Every request, whole.
    raw: Vec<Request>,
    /// The agent's key, whose token [`FakeResults::AGENT_TOKEN`] it takes.
    agent: Option<PublicKey>,
    /// The repository as whose CI a lookup without a token is answered.
    anonymous: Option<String>,
    /// \[ADR 0069\] Every run that came with test files' results, oldest first.
    runs: Vec<Value>,
    /// Each test file's result: its key, `pass` or `fail`, its duration and its run's index.
    units: Vec<(String, String, u64, usize)>,
    /// Each check's reuse state, by lowercase repository and check.
    reuse: BTreeMap<(String, String), Value>,
    /// \[ADR 0147\] What it holds of flaky units, by key: what a record's answer says of a fail
    /// with a level under that key, and what `GET {base}/v0/units/flaky` lists. `None`: a server
    /// from before it, whose answer is `{}` and which has no such endpoint.
    flaky: Option<BTreeMap<String, Value>>,
    /// It answers what a server from before test files' results does: 404.
    no_units: bool,
    /// \[C-38\] Every hint it keeps.
    hints: Vec<Hint>,
    /// What moves each time a hint is sent again: the order in which hints were last seen.
    hint_clock: u64,
    /// It answers the hint requests with this status (404 or 405), as a server from before them.
    no_hints: Option<u16>,
    /// \[RFC 0004 §3.8\] It takes what a server from before tests took: 5,000 results a run in
    /// 1 MiB, and no `savedMs` above 0 with `units.reused` 0.
    older_limits: bool,
    /// \[ADR 0141\] It answers a request with no token as if a sandbox's network had added one.
    proxy: bool,
    /// \[ADR 0141\] What `POST {base}/v0/sessions` carried, each: its bearer and its body.
    sessions: Vec<(String, Value)>,
    /// \[ADR 0172\] It takes several results in one request (`POST {base}/v0/results:batch`).
    batches: bool,
    /// \[ADR 0183\] It answers a lookup of several keys (`POST {base}/v0/lookup`) 404, as a
    /// server from before it.
    no_batch_lookup: bool,
    /// How long it waits before each answer, as a server some way off does.
    delay: Option<std::time::Duration>,
    /// When each request of `seen` arrived, in the same order.
    arrived: Vec<std::time::SystemTime>,
    /// \[ADR 0174\] While set, a lookup's answer waits until the gate opens.
    held: Option<Arc<Gate>>,
    /// \[ADR 0188\] The repositories it holds, by lowercase id.
    repositories: std::collections::BTreeSet<String>,
    /// \[ADR 0194\] A lookup's answer says how long the repository's checks take
    /// (`checkTimes`), as a server after ADR 0194 does.
    check_times: bool,
    /// \[ADR 0188\] Each move it made, old id then new, lowercase, oldest first: the old id leads
    /// to the new one.
    moves: Vec<(String, String)>,
}

/// What a held lookup waits on: open once the test says so.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    opened: Condvar,
}

/// The longest a lookup is held, so that a test that never answers it doesn't hang.
const MOST_HELD: std::time::Duration = std::time::Duration::from_secs(60);

/// \[C-38\] One hint the fake keeps, where it is: what `PUT {base}/v0/units/hints/{sha256}` sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// Lowercase, `""` for none.
    pub repository: String,
    pub check_id: String,
    pub address: String,
    pub os: String,
    pub sha256: String,
    pub body: Vec<u8>,
    /// When it was last seen, on the fake's own clock.
    seen: u64,
}

/// What a fake results server recorded at one moment: results, the runs that came with test
/// files' results and theirs, each check's reuse state, and the hints.
#[derive(Debug, Clone)]
pub struct Recorded {
    results: BTreeMap<String, Vec<Value>>,
    runs: Vec<Value>,
    units: Vec<(String, String, u64, usize)>,
    reuse: BTreeMap<(String, String), Value>,
    hints: Vec<Hint>,
    hint_clock: u64,
}

/// \[C-38\] The most hints a server keeps for one address and system.
pub const HINTS_PER_ADDRESS: usize = 3;
/// \[C-38\] The most addresses a server keeps hints for, for one repository and check.
pub const HINT_ADDRESSES: usize = 50;
/// \[C-38\] The most bytes a hint has.
pub const HINT_BYTES: usize = 2 * 1024 * 1024;

/// A running fake results server for the org [`FakeResults::ORG`].
pub struct FakeResults {
    server: Server,
    state: Arc<Mutex<State>>,
}

impl FakeResults {
    /// The org whose URL the fake answers at.
    pub const ORG: &'static str = "acme";
    /// The token it takes, as `HUSHRUN_TOKEN` with `HUSHRUN_BACKEND` sends it (C-13). It is
    /// neither a personal token nor an agent token, so hushrun registers no machine with it.
    pub const TOKEN: &'static str = "fake-results-token";
    /// The agent token it takes once it knows the agent's key.
    pub const AGENT_TOKEN: &'static str = "hra_fakeresults0123456789abcdefghijABCDEFGH";
    /// \[ADR 0141\] A bearer agent token: it records with no machine's signature.
    pub const BEARER_TOKEN: &'static str = "hra_fakebearer00123456789abcdefghijABCDEFGH";
    /// \[ADR 0141\] The session token `POST {base}/v0/sessions` answers.
    pub const SESSION_TOKEN: &'static str = "hrs_fakesession0123456789abcdefghijABCDEFGH";
    /// \[ADR 0141\] A Codex-style placeholder the fake's "network" takes for a bearer token.
    pub const PLACEHOLDER: &'static str = "codex-secret-placeholder-hushrun";

    pub fn start() -> FakeResults {
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let server = Server::start(move |request| {
            let lookup = (request.method == "GET" && request.path.contains("/v0/results"))
                || (request.method == "POST" && request.path.ends_with("/v0/lookup"));
            let reply = handle(&shared, request);
            let held = lookup
                .then(|| shared.lock().expect("fake results state").held.clone())
                .flatten();
            if let Some(gate) = held {
                let open = gate.open.lock().expect("gate");
                let _ = gate
                    .opened
                    .wait_timeout_while(open, MOST_HELD, |open| !*open)
                    .expect("gate");
            }
            let delay = shared.lock().expect("fake results state").delay;
            match (delay, reply) {
                (Some(delay), Reply::Send(response)) => Reply::Later(delay, response),
                (_, reply) => reply,
            }
        });
        FakeResults { server, state }
    }

    /// The org's URL: `http://127.0.0.1:<port>/o/acme`.
    pub fn url(&self) -> String {
        format!("{}/o/{}", self.server.url(), Self::ORG)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("fake results state")
    }

    /// Waits `delay` before each answer from now on, as a server some way off does: what a run
    /// pays for each request it waits for.
    pub fn delay(&self, delay: std::time::Duration) {
        self.state().delay = Some(delay);
    }

    /// \[ADR 0174\] From now on each lookup (`GET {base}/v0/results…`) is answered only once
    /// [`FakeResults::answer_lookups`] is called: a server slower than any wait, with no timer for
    /// a slow machine to lose a race against. What it answers is decided when the request arrives.
    pub fn hold_lookups(&self) {
        self.state().held = Some(Arc::new(Gate::default()));
    }

    /// Answers the lookups held, and from now on each one as it comes.
    pub fn answer_lookups(&self) {
        if let Some(gate) = self.state().held.take() {
            *gate.open.lock().expect("gate") = true;
            gate.opened.notify_all();
        }
    }

    /// When each request so far arrived, in the order of [`FakeResults::requests`]: for tests of
    /// what a run does before and after a request, by the order of events and never by how long
    /// they took.
    pub fn arrivals(&self) -> Vec<std::time::SystemTime> {
        self.state().arrived.clone()
    }

    /// \[ADR 0147\] Holds `events` flakes in the last 30 days for the unit `key` (64 hex), the
    /// last at `last_at`: a record whose fail under it carries a level hears of them, and
    /// `GET {base}/v0/units/flaky` lists them. A fake never told this is a server from before.
    pub fn hold_flaky(&self, key: &str, events: u64, last_at: &str) {
        self.state().flaky.get_or_insert_with(BTreeMap::new).insert(
            key.to_string(),
            json!({"events": events, "inOneRun": 0, "lastAt": last_at, "by": "key",
                       "level": "file", "firstAt": last_at}),
        );
    }

    /// The keys of the fails the runs so far carried, oldest first.
    pub fn failed_keys(&self) -> Vec<String> {
        self.state()
            .units
            .iter()
            .filter(|(_, result, _, _)| result == "fail")
            .map(|(key, _, _, _)| key.clone())
            .collect()
    }

    /// Answers the next `times` requests with `method` and a path below the org's URL that
    /// contains `path` with `status` and `body`, instead of what the protocol says.
    pub fn answer(&self, method: &str, path: &str, status: u16, body: Value, times: usize) {
        self.state().injected.push(Injected {
            method: method.to_string(),
            path: path.to_string(),
            status,
            body,
            times,
        });
    }

    /// Forgets the answers [`FakeResults::answer`] set that are left: it answers as usual again.
    pub fn forget_answers(&self) {
        self.state().injected.clear();
    }

    /// \[ADR 0188\] Holds the repository `id`, which `POST {base}/v0/repositories:move` may move.
    pub fn hold_repository(&self, id: &str) {
        self.state().repositories.insert(id.to_ascii_lowercase());
    }

    /// \[ADR 0188\] Each move made so far, old id then new, lowercase, oldest first.
    pub fn moves(&self) -> Vec<(String, String)> {
        self.state().moves.clone()
    }

    /// \[ADR 0188\] How long the fake says an old id leads to the new one after a move.
    pub const ALIAS_UNTIL: &'static str = "2027-01-02T00:00:00Z";

    /// \[ADR 0141\] Answers requests with no token as if the sandbox's network had added one.
    pub fn add_credentials_as_a_proxy(&self) {
        self.state().proxy = true;
    }

    /// \[ADR 0141\] Each `POST {base}/v0/sessions` so far: what it carried as its bearer, and its
    /// body.
    pub fn sessions(&self) -> Vec<(String, Value)> {
        self.state().sessions.clone()
    }

    /// What `GET {base}/v0/usage` answers from now on, with 200 (ADR 0032).
    pub fn set_usage(&self, usage: Value) {
        self.state().usage = Some(usage);
    }

    /// What open source repositories recorded for free, as `(repository, checks)`: the `free` of
    /// `GET {base}/v0/usage`'s answer from now on. A test of a server from before the field calls
    /// only [`FakeResults::set_usage`].
    pub fn set_free(&self, free: &[(&str, u64)]) {
        let free = free
            .iter()
            .map(|(repository, checks)| json!({"repository": repository, "checks": checks}))
            .collect();
        self.state().free = Some(Value::Array(free));
    }

    /// \[ADR 0210\] Watch mode is on from now on for `repository`, or with `None` for the whole
    /// org, as hushrun cloud says it (results-v0 §3): a lookup answers no result, and what would
    /// have been reused.
    pub fn set_watch(&self, repository: Option<&str>) {
        self.state().watch.push(repository.map(str::to_string));
    }

    /// \[ADR 0210\] Watch mode is off from now on, everywhere.
    pub fn stop_watching(&self) {
        self.state().watch.clear();
    }

    /// The repository's CI reuses only CI's results from now on, as a lookup `as=ci` finds out
    /// (C-12).
    pub fn set_ci_reuses_only_ci(&self, repository: &str) {
        self.state().ci_only.push(repository.to_string());
    }

    /// A lookup that finds a result says `by` recorded it from now on, as a server does.
    pub fn set_recorded_by(&self, by: &str) {
        self.state().recorded_by = Some(by.to_string());
    }

    /// From now on it answers a lookup as a server from before `?job=` does (results-v0 §3):
    /// the newest result for the key, whatever job recorded it, and no `forJob`.
    pub fn ignore_job_queries(&self) {
        self.state().ignores_job = true;
    }

    /// \[ADR 0052\] From now on a lookup without a token, as `repository`'s CI (`?as=ci&repository=`),
    /// finds what CI recorded, with `recordedBy` `ci` and no `invokedBy`, as hushrun cloud answers
    /// one for a public repository of its open-source program. Nothing else takes no token.
    pub fn answer_without_a_token(&self, repository: &str) {
        self.state().anonymous = Some(repository.to_string());
    }

    /// \[RFC 0004 §3.8\] From now on it takes what a server from before tests as the unit took:
    /// a run's body of 1 MiB at most (413 and a plain-text body past it) and 5,000 results (400
    /// `invalid` past them); and a result whose `units` has `savedMs` above 0 with `reused` 0
    /// gets 400 `invalid`, on `POST {base}/v0/runs/{key}` and `POST {base}/v0/results/{key}`.
    pub fn take_older_limits(&self) {
        self.state().older_limits = true;
    }

    /// \[ADR 0069\] From now on it answers the requests about test files 404, as a server from
    /// before them does.
    pub fn forget_units(&self) {
        self.state().no_units = true;
    }

    /// \[ADR 0069\] How many test files' results it keeps.
    pub fn unit_results(&self) -> usize {
        self.state().units.len()
    }

    /// \[ADR 0069\] Every run that came with test files' results, oldest first.
    /// How many of the test files' and tests' results it keeps are `result` (`pass` or `fail`).
    pub fn unit_results_that(&self, result: &str) -> usize {
        self.state()
            .units
            .iter()
            .filter(|(_, r, _, _)| r == result)
            .count()
    }

    pub fn runs(&self) -> Vec<Value> {
        self.state().runs.clone()
    }

    /// \[C-38\] From now on it answers both hint requests with `status`, 404 or 405, as a server
    /// from before hints does. Test files' results stay as they are.
    pub fn forget_hints(&self, status: u16) {
        self.state().no_hints = Some(status);
    }

    /// \[C-38\] Every hint it keeps, the least recently seen first.
    pub fn hints(&self) -> Vec<Hint> {
        let mut hints = self.state().hints.clone();
        hints.sort_by_key(|h| h.seen);
        hints
    }

    /// \[C-38\] Forgets every hint it keeps, as if none had been sent.
    pub fn drop_hints(&self) {
        self.state().hints.clear();
    }

    /// \[C-38\] Keeps `body` as a hint at a place, as `PUT {base}/v0/units/hints/{sha256}` would:
    /// what a test sends that no machine saw, such as a hint written to mislead.
    pub fn add_hint(&self, repository: &str, check_id: &str, address: &str, os: &str, body: &[u8]) {
        let mut state = self.state();
        put_hint(
            &mut state,
            repository.trim().to_lowercase(),
            check_id,
            address,
            os,
            &Digest::of(body).hex(),
            body,
        );
    }

    /// What it has recorded so far, to put back with [`FakeResults::go_back_to`].
    pub fn recorded_so_far(&self) -> Recorded {
        let state = self.state();
        Recorded {
            results: state.results.clone(),
            runs: state.runs.clone(),
            units: state.units.clone(),
            reuse: state.reuse.clone(),
            hints: state.hints.clone(),
            hint_clock: state.hint_clock,
        }
    }

    /// Forgets everything recorded since `recorded`: a second machine then finds the server as
    /// the first left it, whatever another machine recorded meanwhile, hints included. The
    /// requests it saw stay.
    pub fn go_back_to(&self, recorded: &Recorded) {
        let mut state = self.state();
        state.results = recorded.results.clone();
        state.runs = recorded.runs.clone();
        state.units = recorded.units.clone();
        state.reuse = recorded.reuse.clone();
        state.hints = recorded.hints.clone();
        state.hint_clock = recorded.hint_clock;
    }

    /// \[ADR 0069\] Records a test file's result under `key` (64 hex) with a run of `run`, as a
    /// run would have: what a test makes wrong for the files to see an audit catch it.
    pub fn add_unit_result(&self, key: &str, result: &str, duration_ms: u64, run: Value) {
        let mut state = self.state();
        state.runs.push(run);
        let index = state.runs.len() - 1;
        state
            .units
            .push((key.to_string(), result.to_string(), duration_ms, index));
    }

    /// \[ADR 0069\] A check's reuse state for a repository, as a lookup answers it.
    pub fn reuse_state(&self, repository: &str, check: &str) -> Value {
        self.state()
            .reuse
            .get(&(repository.to_lowercase(), check.to_string()))
            .cloned()
            .unwrap_or_else(|| json!({"state": "on", "generation": 0}))
    }

    /// \[ADR 0194\] From now on a lookup's answer that holds a result says how long each check of
    /// that result's repository takes, `checkTimes`: \[ADR 0201\] the longest of each check's
    /// passes it holds, once for a lookup of several keys (C-12).
    pub fn tell_check_times(&self) {
        self.state().check_times = true;
    }

    /// \[ADR 0183\] From now on it answers `POST {base}/v0/lookup` 404, as a server from before it
    /// does; until then it answers each key as `GET {base}/v0/results/{key}` would.
    pub fn forget_batch_lookup(&self) {
        self.state().no_batch_lookup = true;
    }

    /// \[ADR 0172\] From now on it takes `POST {base}/v0/results:batch`, as a server that has the
    /// request does; until then it answers it 404, as one from before it.
    pub fn take_batches(&self) {
        self.state().batches = true;
    }

    /// Records `result` under `key` (64 hex), the newest there, as another machine would have:
    /// what a test adds behind a machine's back.
    pub fn record(&self, key: &str, result: Value) {
        self.state()
            .results
            .entry(key.to_string())
            .or_default()
            .push(result);
    }

    /// Every result recorded, oldest first for each key.
    pub fn recorded(&self) -> Vec<Value> {
        self.state().results.values().flatten().cloned().collect()
    }

    /// Every result recorded, with its run key's hex, oldest first for each key.
    pub fn recorded_by_key(&self) -> Vec<(String, Value)> {
        self.state()
            .results
            .iter()
            .flat_map(|(key, results)| results.iter().map(move |r| (key.clone(), r.clone())))
            .collect()
    }

    /// Changes every result recorded with `edit`, as a test makes one look as an older client, or
    /// another system, would have recorded it.
    pub fn rewrite(&self, mut edit: impl FnMut(&mut Value)) {
        for results in self.state().results.values_mut() {
            results.iter_mut().for_each(&mut edit);
        }
    }

    /// Every request so far, oldest first.
    pub fn requests(&self) -> Vec<Seen> {
        self.state().seen.clone()
    }

    /// Every request so far, whole: its query, headers and body.
    pub fn raw_requests(&self) -> Vec<Request> {
        self.state().raw.clone()
    }

    /// \[ADR 0046\] The agent `fleet-a` this fake now knows, its token and `key`, as the one string
    /// `hushrun token create` prints for this backend.
    pub fn agent_string(&self, key: &SigningKey) -> String {
        self.state().agent = Some(key.public_key());
        AgentString::encode(&self.url(), Self::AGENT_TOKEN, key.to_pem().as_str())
    }
}

/// Why a result an agent's token sends isn't recorded, as hushrun cloud says it (C-18).
fn agent_refusal(agent: &PublicKey, key: &str, request: &Request) -> Option<Reply> {
    let Some(header) = request.header("hushrun-signature") else {
        return Some(error(401, "machine_required", "no machine signed this"));
    };
    let unknown = || Some(error(401, "machine_unknown", "no machine of the agent's"));
    let Some((keyid, signature)) = header.split_once(' ') else {
        return unknown();
    };
    let Ok(signature) = base64::engine::general_purpose::STANDARD.decode(signature) else {
        return unknown();
    };
    let message = format!(
        "hushrun-result/v1\n{key}\n{}\n",
        Digest::of(&request.body).hex()
    );
    let signed = keyid == agent.keyid()
        && hushrun_attest::keys::verify_signature(agent, message.as_bytes(), &signature);
    if signed { None } else { unknown() }
}

/// The body of a server's 402 for a write the org's plan doesn't allow (ADR 0032): `message`,
/// one line a person can act on, and `upgrade_url`, where an admin upgrades, with the plan and
/// the period's numbers of an org on the Free plan that used its 2,000 checks.
pub fn quota_exceeded(message: &str, upgrade_url: &str) -> Value {
    json!({
        "error": {"code": "quota_exceeded", "message": message},
        "plan": "free",
        "used": 2000,
        "limit": 2000,
        "period_end": "2026-11-01T00:00:00Z",
        "upgrade_url": upgrade_url,
    })
}

fn error(status: u16, code: &str, message: &str) -> Reply {
    Reply::Send(Response::json(
        status,
        &json!({"error": {"code": code, "message": message}}),
    ))
}

/// \[ADR 0188\] `POST {base}/v0/repositories:move` `{"from", "to"}`, as hushrun cloud answers it.
fn move_repository(state: &mut State, token: Option<&str>, body: &[u8]) -> Reply {
    if token != Some(FakeResults::TOKEN) {
        return error(
            403,
            "forbidden",
            "only an owner or an admin of the org moves a repository",
        );
    }
    let body = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
    let (Some(from), Some(to)) = (body["from"].as_str(), body["to"].as_str()) else {
        return error(400, "invalid", "the body is {\"from\": <id>, \"to\": <id>}");
    };
    let (from, to) = (from.to_ascii_lowercase(), to.to_ascii_lowercase());
    let moved = json!({"moved": true, "alias_until": FakeResults::ALIAS_UNTIL});
    // The same move again, as a retry sends it: answered as the first was.
    if state.moves.contains(&(from.clone(), to.clone())) {
        return Reply::Send(Response::json(200, &moved));
    }
    if state.repositories.contains(&to) {
        return error(
            409,
            "conflict",
            &format!("{to} is a repository here already"),
        );
    }
    if !state.repositories.remove(&from) {
        return error(404, "not_found", &format!("no repository {from} here"));
    }
    state.repositories.insert(to.clone());
    state.moves.push((from, to));
    Reply::Send(Response::json(200, &moved))
}

fn handle(state: &Mutex<State>, request: Request) -> Reply {
    let base = format!("/o/{}/", FakeResults::ORG);
    let below = request.path.strip_prefix(&base).map(str::to_string);
    let bearer = request.header("authorization").map(str::to_string);
    let mut state = state.lock().expect("fake results state");
    state.seen.push(Seen {
        method: request.method.clone(),
        path: below.clone().unwrap_or_else(|| request.path.clone()),
        authorization: bearer.clone(),
    });
    state.raw.push(request.clone());
    state.arrived.push(std::time::SystemTime::now());
    let Some(path) = below else {
        return error(404, "not_found", "no such org");
    };
    let query = |name: &str| {
        request
            .query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let mut agent = None;
    let mut anonymous = false;
    match bearer.as_deref().and_then(|v| v.strip_prefix("Bearer ")) {
        Some(FakeResults::TOKEN) => {}
        Some(FakeResults::AGENT_TOKEN) if state.agent.is_some() => agent = state.agent,
        Some(FakeResults::BEARER_TOKEN | FakeResults::SESSION_TOKEN | FakeResults::PLACEHOLDER) => {
        }
        // An ID token, Cursor's or GitHub's, swaps for a session and is good for nothing else.
        Some(token) if path == "v0/sessions" && token.split('.').count() == 3 => {}
        None if state.proxy => {}
        Some(_) => return error(401, "unauthenticated", "this token is unknown here"),
        None if request.method == "GET"
            && path.starts_with("v0/results/")
            && query("as") == Some("ci")
            && state.anonymous.as_deref().is_some_and(|own| {
                query("repository").is_some_and(|asked| asked.eq_ignore_ascii_case(own))
            }) =>
        {
            anonymous = true;
        }
        None => {
            return error(
                401,
                "unauthenticated",
                "no token: run hushrun login, set HUSHRUN_TOKEN, or in GitHub Actions give the job `permissions: id-token: write`",
            );
        }
    }
    let injected = state
        .injected
        .iter_mut()
        .find(|i| i.times > 0 && i.method == request.method && path.contains(i.path.as_str()));
    if let Some(injected) = injected {
        injected.times -= 1;
        return Reply::Send(Response::json(injected.status, &injected.body));
    }
    // \[C-38\] Hints, which a server from before test files' results doesn't know either.
    if path.starts_with("v0/units/hints/") {
        if state.no_units {
            return error(404, "not_found", "no such endpoint");
        }
        if let Some(status) = state.no_hints {
            return error(status, "not_found", "no such endpoint");
        }
        return hints(&mut state, &request, &path);
    }
    // \[ADR 0069\] A check's test files (results-v0 §3).
    if path.starts_with("v0/runs/") || path.starts_with("v0/units/") {
        if state.no_units {
            return error(404, "not_found", "no such endpoint");
        }
        return units(&mut state, &request, &path, agent.as_ref());
    }
    // \[ADR 0188\] A repository's move, an owner's or an admin's alone.
    if request.method == "POST" && path == "v0/repositories:move" {
        let token = bearer.as_deref().and_then(|v| v.strip_prefix("Bearer "));
        return move_repository(&mut state, token, &request.body);
    }
    if request.method == "POST" && path == "v0/sessions" {
        let body = serde_json::from_slice::<Value>(&request.body).unwrap_or(Value::Null);
        let carried = bearer
            .as_deref()
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_string();
        if carried == FakeResults::SESSION_TOKEN {
            return error(403, "forbidden", "a session can't make another");
        }
        state.sessions.push((carried, body.clone()));
        let agent = if bearer
            .as_deref()
            .is_some_and(|b| b.matches('.').count() == 2)
        {
            "cursor"
        } else {
            "fleet-a"
        };
        return Reply::Send(Response::json(
            201,
            &json!({
                "token": FakeResults::SESSION_TOKEN,
                "prefix": &FakeResults::SESSION_TOKEN[..10],
                "repository": body["repository"].as_str().unwrap_or("github.com/acme/shop"),
                "agent": agent,
                "as": format!("agent:{agent}"),
                "expires_at": "2099-01-01T00:00:00.000Z",
                "backend": format!("/o/{}", FakeResults::ORG),
            }),
        ));
    }
    // \[ADR 0183\] Several keys' lookups in one request, each answered as its `GET` would be: an
    // answer a test set for the `GET` of one of them answers the whole request.
    if request.method == "POST" && path == "v0/lookup" {
        if state.no_batch_lookup {
            return error(404, "not_found", "no such endpoint");
        }
        let Some(keys) = serde_json::from_slice::<Value>(&request.body)
            .ok()
            .and_then(|body| body["keys"].as_array().cloned())
        else {
            return error(400, "invalid", "the body is {\"keys\": [...]}");
        };
        let keys: Vec<String> = keys
            .iter()
            .map(|key| key.as_str().unwrap_or_default().to_string())
            .collect();
        if keys.is_empty() || keys.len() > 100 {
            return error(400, "invalid", "a lookup asks for 1 to 100 keys");
        }
        for (i, key) in keys.iter().enumerate() {
            if !hex64(key) {
                return error(
                    400,
                    "invalid",
                    &format!("keys[{i}] is 64 lowercase hex characters"),
                );
            }
            if keys[..i].contains(key) {
                return error(400, "invalid", &format!("keys[{i}] is there twice"));
            }
        }
        let set = state.injected.iter_mut().find(|i| {
            i.times > 0
                && i.method == "GET"
                && keys
                    .iter()
                    .any(|key| format!("v0/results/{key}").contains(i.path.as_str()))
        });
        if let Some(set) = set {
            set.times -= 1;
            return Reply::Send(Response::json(set.status, &set.body));
        }
        let mut marks = Value::Null;
        let results: Vec<Value> = keys
            .iter()
            .map(|key| {
                let mut answer = newest(&state, key, &request, anonymous);
                if let Some(fields) = answer.as_object_mut() {
                    for mark in ["ciOnly", "forJob", "checkTimes"] {
                        if let Some(value) = fields.remove(mark) {
                            marks[mark] = value;
                        }
                    }
                }
                answer["key"] = json!(key);
                answer
            })
            .collect();
        let watched = results.iter().any(|answer| answer["watch"] == true);
        let mut answer = json!({"results": results});
        if watched {
            answer["watch"] = json!(true);
        }
        if let Some(fields) = marks.as_object() {
            for (mark, value) in fields {
                answer[mark] = value.clone();
            }
        }
        return Reply::Send(Response::json(200, &answer));
    }
    // \[ADR 0172\] Several results in one request: each is its own text, signed as it would be
    // alone, recorded or refused on its own, and answered in order.
    if request.method == "POST" && path == "v0/results:batch" && state.batches {
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return error(400, "invalid", "not a batch of results");
        };
        let items = body["results"].as_array().cloned().unwrap_or_default();
        if body["schema"] != "hushrun.results-batch/v0" || items.is_empty() || items.len() > 100 {
            return error(400, "invalid", "a batch is 1 to 100 results");
        }
        let mut answers = Vec::new();
        for item in items {
            let (Some(key), Some(text)) = (item["key"].as_str(), item["body"].as_str()) else {
                answers.push(
                    json!({"status": 400, "error": {"code": "invalid", "message": "not a result"}}),
                );
                continue;
            };
            if let Some(agent) = agent {
                let alone = Request {
                    body: text.as_bytes().to_vec(),
                    headers: item["signature"]
                        .as_str()
                        .map(|s| vec![("hushrun-signature".to_string(), s.to_string())])
                        .unwrap_or_default(),
                    ..request.clone()
                };
                if agent_refusal(&agent, key, &alone).is_some() {
                    answers.push(json!({"status": 401, "error": {"code": "machine_unknown", "message": "no machine of the agent's"}}));
                    continue;
                }
            }
            match serde_json::from_str::<Value>(text) {
                Ok(result) if hex64(key) => {
                    let kept = state.results.entry(key.to_string()).or_default();
                    // The same caller's result of the same key and body is taken once.
                    if kept.contains(&result) {
                        answers.push(json!({"status": 201, "duplicate": true}));
                    } else {
                        kept.push(result);
                        answers.push(json!({"status": 201}));
                    }
                }
                _ => answers.push(json!({"status": 400, "error": {"code": "invalid", "message": "not a run result"}})),
            }
        }
        return Reply::Send(Response::json(200, &json!({"results": answers})));
    }
    let key = path.strip_prefix("v0/results/").map(str::to_string);
    match (request.method.as_str(), path.as_str(), key) {
        ("GET", "v0", _) if agent.is_some() => Reply::Send(Response::json(
            200,
            &json!({
                "protocol": "hushrun-results/v0",
                "org": FakeResults::ORG,
                "as": "agent:fleet-a",
                "token": {
                    "kind": "agent",
                    "name": "fleet-a",
                    "prefix": &FakeResults::AGENT_TOKEN[..10],
                    "repository": null,
                    "expires_at": "2026-11-19T10:00:00.000Z",
                    "results_per_minute": 300,
                },
            }),
        )),
        ("GET", "v0", _) => Reply::Send(Response::json(
            200,
            &json!({
                "protocol": "hushrun-results/v0",
                "org": FakeResults::ORG,
                "as": "user:ana@acme.dev",
            }),
        )),
        ("GET", "v0/usage", _) => match &state.usage {
            Some(usage) => {
                let mut usage = usage.clone();
                if let Some(free) = &state.free {
                    usage["free"] = free.clone();
                }
                Reply::Send(Response::json(200, &usage))
            }
            None => error(404, "not_found", "no such endpoint"),
        },
        ("GET", _, Some(key)) => Reply::Send(Response::json(
            200,
            &newest(&state, &key, &request, anonymous),
        )),
        ("POST", _, Some(key)) => {
            if let Some(refused) = agent.and_then(|agent| agent_refusal(&agent, &key, &request)) {
                return refused;
            }
            match serde_json::from_slice::<Value>(&request.body) {
                Ok(result) if state.older_limits && saved_without_reuse(&result) => {
                    error(400, "invalid", SAVED_WITHOUT_REUSE)
                }
                Ok(result) => {
                    state.results.entry(key).or_default().push(result);
                    Reply::Send(Response::json(201, &json!({})))
                }
                Err(_) => error(400, "invalid", "not a run result"),
            }
        }
        _ => error(404, "not_found", "no such endpoint"),
    }
}

/// What `GET {base}/v0/results/{key}` answers of `key` with the request's `query`, as hushrun
/// cloud does (results-v0 §3); `anonymous`, asked with no token as a repository's CI.
fn newest(state: &State, key: &str, request: &Request, anonymous: bool) -> Value {
    let query = |name: &str| {
        request
            .query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    // What a repository's CI would find, asked from anywhere (C-12).
    let ci_only = !anonymous
        && query("as") == Some("ci")
        && query("repository")
            .is_some_and(|repository| state.ci_only.iter().any(|r| r == repository));
    // The newest that counts in a job, and a variant of it (results-v0 §3).
    let job = query("job").filter(|_| !state.ignores_job);
    let variant = query("variant");
    let counts = |r: &Value| {
        let Some(job) = job else {
            return true;
        };
        match (r["provider"].as_str(), r["job"].as_str()) {
            (Some("local"), _) => variant.is_none(),
            (_, Some(recorded)) => recorded == job && r["variant"]["key"].as_str() == variant,
            (Some("generic"), None) => variant.is_none(),
            _ => false,
        }
    };
    // Like a server: skips never answer a lookup (C-10), and without a token, only what CI
    // recorded does.
    let ci_results = ci_only || anonymous;
    let mut newest = state
        .results
        .get(key)
        .and_then(|results| {
            results.iter().rev().find(|r| {
                r["result"] != "skip" && (!ci_results || r["provider"] != "local") && counts(r)
            })
        })
        .cloned();
    if anonymous && let Some(fields) = newest.as_mut().and_then(Value::as_object_mut) {
        fields.remove("invokedBy");
    }
    // \[ADR 0210\] Watch mode: of the org, the repository the lookup names, or the result's.
    let watched = state.watch.iter().any(|watch| match watch {
        None => true,
        Some(watched) => [
            query("repository"),
            newest.as_ref().and_then(|r| r["repository"].as_str()),
        ]
        .into_iter()
        .flatten()
        .any(|repository| repository.eq_ignore_ascii_case(watched)),
    });
    if watched {
        let mut answer = json!({"result": null, "watch": true});
        if let Some(would) = newest {
            answer["wouldReuse"] = would;
        }
        if job.is_some() {
            answer["forJob"] = json!(true);
        }
        return answer;
    }
    let found = newest.is_some();
    let mut answer = json!({"result": newest});
    let by = if anonymous {
        Some("ci")
    } else {
        state.recorded_by.as_deref()
    };
    if let (true, Some(by)) = (found, by) {
        answer["recordedBy"] = json!(by);
    }
    if ci_only {
        answer["ciOnly"] = json!(true);
    }
    if job.is_some() {
        answer["forJob"] = json!(true);
    }
    // \[ADR 0194\] How long the result's repository's checks take: \[ADR 0201\] the longest pass
    // of each.
    if let Some(repository) = newest
        .as_ref()
        .and_then(|r| r["repository"].as_str())
        .filter(|_| state.check_times)
    {
        let mut longest: BTreeMap<String, u64> = BTreeMap::new();
        for result in state.results.values().flatten() {
            if result["repository"].as_str() != Some(repository) || result["result"] != "pass" {
                continue;
            }
            if let (Some(check), Some(ms)) =
                (result["check"].as_str(), result["durationMs"].as_u64())
            {
                let kept = longest.entry(check.to_string()).or_insert(ms);
                *kept = (*kept).max(ms);
            }
        }
        let checks: Vec<Value> = longest
            .into_iter()
            .map(|(check, ms)| json!({"check": check, "durationMs": ms}))
            .collect();
        answer["checkTimes"] = json!({"repository": repository, "checks": checks});
    }
    answer
}

/// What a server from before tests as the unit says of `savedMs` above 0 with `units.reused` 0.
const SAVED_WITHOUT_REUSE: &str = "a result's `units` is {\"total\", \"ran\", \"reused\"}, whole numbers of its test files where ran and reused add up to at most total, with `savedMs`, the milliseconds what was reused took when it ran, 0 when none was reused";

/// Whether a result's `units` has `savedMs` above 0 with `reused` 0, which a server from before
/// tests as the unit refuses.
fn saved_without_reuse(result: &Value) -> bool {
    let units = &result["units"];
    units["savedMs"].as_u64().is_some_and(|ms| ms > 0) && units["reused"].as_u64() == Some(0)
}

/// Whether a run's result counts in the job `job`, of the variant `variant` (results-v0 §3).
fn counts_in(r: &Value, job: Option<&str>, variant: Option<&str>) -> bool {
    let Some(job) = job else {
        return true;
    };
    match (r["provider"].as_str(), r["job"].as_str()) {
        (Some("local"), _) => variant.is_none(),
        (_, Some(recorded)) => recorded == job && r["variant"]["key"].as_str() == variant,
        (Some("generic"), None) => variant.is_none(),
        _ => false,
    }
}

/// \[ADR 0069\] `POST {base}/v0/runs/{key}`, `…/units/lookup` and `…/units/reuse`, as hushrun
/// cloud answers them.
fn units(state: &mut State, request: &Request, path: &str, agent: Option<&PublicKey>) -> Reply {
    // \[ADR 0147\] The flaky units it holds, each as a record's answer says it, with its key.
    if path == "v0/units/flaky" {
        let Some(flaky) = &state.flaky else {
            return error(404, "not_found", "no such endpoint");
        };
        if request.method != "GET" {
            return error(405, "invalid", "another method");
        }
        let items: Vec<Value> = flaky
            .iter()
            .map(|(key, told)| {
                let mut item = told.clone();
                item["key"] = json!(key);
                item
            })
            .collect();
        return Reply::Send(Response::json(200, &json!({"days": 30, "flaky": items})));
    }
    if request.method != "POST" {
        return error(405, "invalid", "another method");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
        return error(400, "invalid", "not JSON");
    };
    if let Some(key) = path.strip_prefix("v0/runs/") {
        if let Some(refused) = agent.and_then(|agent| agent_refusal(agent, key, request)) {
            return refused;
        }
        if body["schema"] != "hushrun.run-units/v0" {
            return error(400, "invalid", "not a run with its test files' results");
        }
        // \[RFC 0004 §3.8\] The limits: a server from before tests' results, or this one.
        let count = body["units"].as_array().map_or(0, Vec::len);
        let (most, most_bytes) = if state.older_limits {
            (5_000, 1 << 20)
        } else {
            (50_000, 8 << 20)
        };
        if request.body.len() > most_bytes {
            return Reply::Send(Response::bytes(
                413,
                "Failed to buffer the request body: length limit exceeded",
            ));
        }
        if count > most {
            let message = if state.older_limits {
                format!("a run records at most 5000 test files' results, and this one has {count}")
            } else {
                format!(
                    "a run records at most 50000 results of its test files and tests, and this one has {count}"
                )
            };
            return error(400, "invalid", &message);
        }
        if state.older_limits && saved_without_reuse(&body["result"]) {
            return error(400, "invalid", SAVED_WITHOUT_REUSE);
        }
        let result = body["result"].clone();
        state
            .results
            .entry(key.to_string())
            .or_default()
            .push(result.clone());
        state.runs.push(result);
        let index = state.runs.len() - 1;
        for unit in body["units"].as_array().into_iter().flatten() {
            state.units.push((
                unit["key"].as_str().unwrap_or_default().to_string(),
                unit["result"].as_str().unwrap_or_default().to_string(),
                unit["durationMs"].as_u64().unwrap_or_default(),
                index,
            ));
        }
        // \[ADR 0147\] What it holds of the fails that carry a level.
        let mut flaky = serde_json::Map::new();
        for unit in body["units"].as_array().into_iter().flatten() {
            let key = unit["key"].as_str().unwrap_or_default();
            if unit["result"] == "fail"
                && unit["level"].is_string()
                && let Some(told) = state.flaky.as_ref().and_then(|f| f.get(key))
            {
                flaky.insert(key.to_string(), told.clone());
            }
        }
        if flaky.is_empty() {
            return Reply::Send(Response::json(201, &json!({})));
        }
        return Reply::Send(Response::json(201, &json!({"flaky": flaky})));
    }
    let check = body["check"].as_str().unwrap_or_default().to_string();
    let repository = body["repository"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let reuse_key = (repository, check);
    let reuse = state
        .reuse
        .get(&reuse_key)
        .cloned()
        .unwrap_or_else(|| json!({"state": "on", "generation": 0}));
    match path {
        "v0/units/lookup" => {
            let job = body["job"].as_str();
            let variant = body["variant"].as_str();
            let mut units = serde_json::Map::new();
            let mut runs: Vec<Value> = Vec::new();
            let mut index: BTreeMap<usize, usize> = BTreeMap::new();
            for key in body["keys"].as_array().into_iter().flatten() {
                let key = key.as_str().unwrap_or_default();
                let newest =
                    state.units.iter().rev().find(|(k, _, _, run)| {
                        k == key && counts_in(&state.runs[*run], job, variant)
                    });
                if let Some((_, result, ms, run)) = newest {
                    let at = *index.entry(*run).or_insert_with(|| {
                        runs.push(state.runs[*run].clone());
                        runs.len() - 1
                    });
                    units.insert(
                        key.to_string(),
                        json!({"result": result, "durationMs": ms, "run": at}),
                    );
                }
            }
            let mut answer = json!({"units": units, "runs": runs, "reuse": reuse});
            if job.is_some() {
                answer["forJob"] = json!(true);
            }
            Reply::Send(Response::json(200, &answer))
        }
        "v0/units/reuse" => match body["state"].as_str() {
            Some("suspended") => {
                if reuse["state"] != "suspended" {
                    let generation = reuse["generation"].as_i64().unwrap_or(0) + 1;
                    state.reuse.insert(
                        reuse_key.clone(),
                        json!({"state": "suspended", "generation": generation,
                               "suspendedAt": "2026-11-10T12:00:00.000Z",
                               "suspendedBy": "user:ana@acme.dev"}),
                    );
                }
                let now = state.reuse[&reuse_key].clone();
                Reply::Send(Response::json(200, &json!({"reuse": now})))
            }
            Some("on") => {
                if agent.is_some() {
                    return error(
                        403,
                        "forbidden",
                        "an agent token can't turn reuse on again: a person does",
                    );
                }
                let generation = reuse["generation"].as_i64().unwrap_or(0);
                if reuse["state"] != "suspended" || body["generation"].as_i64() != Some(generation)
                {
                    return Reply::Send(Response::json(
                        409,
                        &json!({"error": {"code": "conflict", "message": "stale"}, "reuse": reuse}),
                    ));
                }
                let now = json!({"state": "on", "generation": generation + 1,
                                 "suspendedAt": reuse["suspendedAt"], "suspendedBy": reuse["suspendedBy"],
                                 "resumedAt": "2026-11-10T13:00:00.000Z", "resumedBy": "user:ana@acme.dev"});
                state.reuse.insert(reuse_key, now.clone());
                Reply::Send(Response::json(200, &json!({"reuse": now})))
            }
            _ => error(400, "invalid", "`state` is suspended or on"),
        },
        _ => error(404, "not_found", "no such endpoint"),
    }
}

/// Whether `text` is 64 lowercase hex characters.
fn hex64(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// \[C-38\] Where a hint is, from four values as a request carries them, or the 400 that names
/// what doesn't fit (results-v0, Hints).
fn hint_place(
    repository: Option<&str>,
    check_id: Option<&str>,
    address: Option<&str>,
    os: Option<&str>,
) -> Result<(String, String, String, String), Reply> {
    let repository = repository.unwrap_or_default().trim().to_lowercase();
    if repository.len() > 200 {
        return Err(error(
            400,
            "invalid",
            "`repository` is longer than 200 bytes",
        ));
    }
    let check_id = check_id
        .filter(|c| hex64(c))
        .ok_or_else(|| error(400, "invalid", "`checkId` is 64 lowercase hex characters"))?;
    let address = address
        .filter(|a| hex64(a))
        .ok_or_else(|| error(400, "invalid", "`address` is 64 lowercase hex characters"))?;
    let os = os
        .filter(|o| ["linux", "macos", "windows"].contains(o))
        .ok_or_else(|| error(400, "invalid", "`os` is linux, macos or windows"))?;
    Ok((
        repository,
        check_id.to_string(),
        address.to_string(),
        os.to_string(),
    ))
}

/// \[C-38\] Keeps one hint, or sees it again: the same bytes at the same place are one hint,
/// whose time moves. Past the limits, what was seen least recently goes, never this one. `true`
/// when it is new.
fn put_hint(
    state: &mut State,
    repository: String,
    check_id: &str,
    address: &str,
    os: &str,
    sha256: &str,
    body: &[u8],
) -> bool {
    state.hint_clock += 1;
    let now = state.hint_clock;
    let at = |h: &Hint| {
        h.repository == repository && h.check_id == check_id && h.address == address && h.os == os
    };
    if let Some(hint) = state.hints.iter_mut().find(|h| at(h) && h.sha256 == sha256) {
        hint.seen = now;
        return false;
    }
    state.hints.push(Hint {
        repository: repository.clone(),
        check_id: check_id.to_string(),
        address: address.to_string(),
        os: os.to_string(),
        sha256: sha256.to_string(),
        body: body.to_vec(),
        seen: now,
    });
    // At most 3 for the address and system.
    let mut here: Vec<u64> = state
        .hints
        .iter()
        .filter(|h| at(h))
        .map(|h| h.seen)
        .collect();
    here.sort_unstable_by(|a, b| b.cmp(a));
    if let Some(oldest_kept) = here.get(HINTS_PER_ADDRESS - 1).copied() {
        state.hints.retain(|h| !at(h) || h.seen >= oldest_kept);
    }
    // At most 50 addresses for the repository and check, every system together.
    let mut addresses: BTreeMap<String, u64> = BTreeMap::new();
    for h in state
        .hints
        .iter()
        .filter(|h| h.repository == repository && h.check_id == check_id)
    {
        let seen = addresses.entry(h.address.clone()).or_default();
        *seen = (*seen).max(h.seen);
    }
    if addresses.len() > HINT_ADDRESSES {
        let drop = addresses.len() - HINT_ADDRESSES;
        let mut by_seen: Vec<(u64, String)> = addresses
            .into_iter()
            .filter(|(a, _)| a != address)
            .map(|(a, s)| (s, a))
            .collect();
        by_seen.sort();
        let gone: Vec<String> = by_seen.into_iter().take(drop).map(|(_, a)| a).collect();
        state.hints.retain(|h| {
            !(h.repository == repository && h.check_id == check_id && gone.contains(&h.address))
        });
    }
    true
}

/// \[C-38\] `PUT {base}/v0/units/hints/{sha256}` and `POST {base}/v0/units/hints/lookup`, as
/// hushrun cloud answers them (results-v0, Hints).
fn hints(state: &mut State, request: &Request, path: &str) -> Reply {
    let query = |name: &str| {
        request
            .query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if path == "v0/units/hints/lookup" {
        if request.method != "POST" {
            return error(405, "invalid", "another method");
        }
        let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
            return error(400, "invalid", "not JSON");
        };
        let (repository, check_id, address, os) = match hint_place(
            body["repository"].as_str(),
            body["checkId"].as_str(),
            body["address"].as_str(),
            body["os"].as_str(),
        ) {
            Ok(place) => place,
            Err(reply) => return reply,
        };
        let mut found: Vec<&Hint> = state
            .hints
            .iter()
            .filter(|h| {
                h.repository == repository
                    && h.check_id == check_id
                    && h.address == address
                    && h.os == os
            })
            .collect();
        found.sort_by(|a, b| b.seen.cmp(&a.seen));
        let answer: Vec<Value> = found
            .into_iter()
            .take(HINTS_PER_ADDRESS)
            .map(|h| {
                json!({
                    "sha256": h.sha256,
                    "body": base64::engine::general_purpose::STANDARD.encode(&h.body),
                })
            })
            .collect();
        return Reply::Send(Response::json(200, &json!({"hints": answer})));
    }
    let Some(sha256) = path.strip_prefix("v0/units/hints/") else {
        return error(404, "not_found", "no such endpoint");
    };
    if request.method != "PUT" {
        return error(405, "invalid", "another method");
    }
    if request.body.len() > HINT_BYTES {
        return error(413, "too_large", "a hint is at most 2 MiB");
    }
    if !hex64(sha256) {
        return error(
            400,
            "invalid",
            "the path's SHA-256 is 64 lowercase hex characters",
        );
    }
    let (repository, check_id, address, os) = match hint_place(
        query("repository"),
        query("checkId"),
        query("address"),
        query("os"),
    ) {
        Ok(place) => place,
        Err(reply) => return reply,
    };
    if request.body.is_empty() {
        return error(400, "invalid", "an empty hint");
    }
    if Digest::of(&request.body).hex() != sha256 {
        return error(400, "invalid", "the body's SHA-256 isn't the path's");
    }
    let new = put_hint(
        state,
        repository,
        &check_id,
        &address,
        &os,
        sha256,
        &request.body,
    );
    Reply::Send(Response::json(if new { 201 } else { 200 }, &json!({})))
}
