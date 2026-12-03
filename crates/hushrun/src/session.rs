//! \[ADR 0141\] Session tokens (C-142): a short credential for one repository that a sandbox's agent
//! gets for a longer one, at `POST {base}/v0/sessions`, and keeps in `sessions.json` beside the
//! credentials file, by origin. `hushrun login --session` makes one with what the environment
//! holds: a bearer agent token (`HUSHRUN_TOKEN`), a Cursor cloud agent's ID token
//! (minted over `CURSOR_AGENT_SOCKET`), or a GitHub Actions job's ID token (Copilot's setup steps).
//! Runs read the file, and in a Cursor cloud agent's sandbox get a session by themselves.
//!
//! A credential goes only where it may (C-13): to hushrun's host, or to a backend the environment
//! or the command line names, never to one a repository's file chose. `HUSHRUN_AGENT` is never
//! swapped: it holds a key, and signs as it is.
//!
//! The file is written whole (a temporary file and a rename, readable by its owner only) while a
//! lock is held, so two sessions made at once keep each other's origins. A session past its expiry
//! by this machine's clock is not read; the server judges it by its own clock anyway. No session
//! token, and no ID token, is ever printed.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use hushrun_core::ledger_url::LedgerUrl;
use hushrun_ledger::{HttpLedger, OidcEndpoint, Options, Secret};

use crate::credentials::{self, Credentials};

/// What a session token starts with.
pub const PREFIX: &str = "hrs_";

/// A session is read until this long before its expiry, so a run doesn't start with one that
/// ends on its way.
const MARGIN_MS: i64 = 60_000;

/// How long a request to swap a credential may take.
const BUDGET: Duration = Duration::from_secs(15);

/// Whether `token` is a session token.
pub fn is_session_token(token: &str) -> bool {
    token.starts_with(PREFIX)
}

/// One session, as the file keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The org's URL it was made at.
    pub backend: String,
    pub token: String,
    pub repository: String,
    /// Its results record as `agent:<agent>`.
    pub agent: String,
    /// Milliseconds since the epoch.
    pub expires_at: i64,
    /// What it was swapped for: `agent token`, `Cursor` or `GitHub Actions`.
    pub source: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    /// By origin, `https://host`.
    #[serde(default)]
    sessions: BTreeMap<String, Session>,
}

/// `sessions.json` beside the credentials file.
pub fn path() -> Option<PathBuf> {
    Credentials::path().map(|path| path.with_file_name("sessions.json"))
}

/// The session for `origin` that is good at `now_ms`, when there is one.
pub fn load_for(origin: &str, now_ms: i64) -> Option<Session> {
    load_at(&path()?, origin, now_ms)
}

fn load_at(path: &Path, origin: &str, now_ms: i64) -> Option<Session> {
    load_from(path)
        .ok()?
        .sessions
        .remove(origin)
        .filter(|session| session.expires_at - MARGIN_MS > now_ms)
}

fn load_from(path: &Path) -> anyhow::Result<File> {
    match std::fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).with_context(|| format!("reading {}", path.display()))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(File::default()),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

/// Saves `session` for its backend's origin, with the lock held; where the file is.
pub fn save(session: &Session) -> anyhow::Result<PathBuf> {
    let path = path().ok_or_else(|| {
        anyhow!("there is no configuration directory to keep a session in: set HUSHRUN_CREDENTIALS")
    })?;
    let url = LedgerUrl::parse(&session.backend).map_err(|e| anyhow!("{e}"))?;
    let origin = credentials::origin(&url);
    save_at(&path, &origin, session)?;
    Ok(path)
}

fn save_at(path: &Path, origin: &str, session: &Session) -> anyhow::Result<()> {
    let _lock = lock_sessions(path)?;
    save_locked(path, origin, session)
}

/// Takes `sessions.json`'s lock, beside it, and holds it while the file lives: what reads the file
/// to decide, and writes it, does both under it.
fn lock_sessions(path: &Path) -> anyhow::Result<std::fs::File> {
    let dir = path.parent().unwrap_or(Path::new("."));
    lock_file(&dir.join("sessions.json.lock"))
        .with_context(|| format!("locking {}", path.display()))
}

/// Opens `path`, made if missing, and holds an exclusive lock on it while the file lives. A
/// filesystem that can't lock is taken as it is, and said in the log.
fn lock_file(path: &Path) -> io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    if let Err(err) = lock.lock() {
        tracing::debug!("can't lock {}: {err}", path.display());
    }
    Ok(lock)
}

/// Saves `session` for `origin`, with `sessions.json`'s lock already held.
fn save_locked(path: &Path, origin: &str, session: &Session) -> anyhow::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut file = load_from(path).unwrap_or_default();
    file.sessions.insert(origin.to_string(), session.clone());
    let temp = dir.join(format!(".sessions-{}.tmp", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut out = credentials::create_private(&temp)?;
        out.write_all(&serde_json::to_vec_pretty(&file)?)?;
        out.write_all(b"\n")?;
        out.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if let Err(err) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(err).with_context(|| format!("writing {}", path.display()));
    }
    Ok(())
}

/// What a session is swapped for.
enum Parent {
    AgentToken(String),
    Cursor(String),
    Github(OidcEndpoint),
}

impl Parent {
    fn source(&self) -> &'static str {
        match self {
            Parent::AgentToken(_) => "agent token",
            Parent::Cursor(_) => "Cursor",
            Parent::Github(_) => "GitHub Actions",
        }
    }
}

/// The credential this environment can swap for a session at `base`, in order: an agent token,
/// a Cursor cloud agent's ID token, a GitHub Actions job's ID token.
fn parent(env: &hushrun_ci::Env, base: &LedgerUrl) -> anyhow::Result<Parent> {
    if let Some(token) = env
        .get("HUSHRUN_TOKEN")
        .map(str::trim)
        .filter(|token| token.starts_with(crate::results::AGENT_TOKEN_PREFIX))
    {
        return Ok(Parent::AgentToken(token.to_string()));
    }
    if let Some(socket) = env.get(CURSOR_SOCKET) {
        let audience = credentials::origin(base);
        return cursor_token(socket, &audience).map(Parent::Cursor);
    }
    let endpoint = env.sandbox_github_id_token().map_or_else(
        || {
            let url = env.get("ACTIONS_ID_TOKEN_REQUEST_URL")?;
            let token = env.get("ACTIONS_ID_TOKEN_REQUEST_TOKEN")?;
            Some((url.to_string(), token.to_string()))
        },
        |(url, token)| Some((url.to_string(), token.to_string())),
    );
    if let Some((url, token)) = endpoint {
        return Ok(Parent::Github(OidcEndpoint {
            url,
            token: Secret::new(token),
        }));
    }
    Err(anyhow!(
        "nothing here to swap for a session: set HUSHRUN_TOKEN to an agent token, or run this in a Cursor cloud agent (CURSOR_AGENT_SOCKET) or a GitHub Actions job with `permissions: id-token: write`"
    ))
}

/// Swaps this environment's credential for a session at `base`, of `repository` (for an org-wide
/// agent token), lasting `hours`.
pub fn obtain(
    env: &hushrun_ci::Env,
    base: &LedgerUrl,
    repository: Option<&str>,
    hours: Option<u32>,
) -> anyhow::Result<Session> {
    if env.agent().is_some() {
        return Err(anyhow!(
            "HUSHRUN_AGENT holds the agent's key, and records as it is: a session is for a sandbox with a bearer token, Cursor's or GitHub's ID token"
        ));
    }
    let parent = parent(env, base)?;
    // A token that names no team can't be linked: the server would only refuse it.
    if let Parent::Cursor(token) = &parent
        && names_team(token) == Some(false)
    {
        return Err(anyhow::Error::new(NoTeam));
    }
    let source = parent.source();
    let options = match parent {
        Parent::AgentToken(token) | Parent::Cursor(token) => Options {
            budget: Some(BUDGET),
            token: Some(Secret::new(token)),
            token_command: None,
            github_oidc: None,
        },
        Parent::Github(endpoint) => Options {
            budget: Some(BUDGET),
            token: None,
            token_command: None,
            github_oidc: Some(endpoint),
        },
    };
    let ledger = HttpLedger::open(base, &options).map_err(crate::results::plain)?;
    let mut body = json!({});
    if let Some(repository) = repository {
        body["repository"] = json!(repository);
    }
    if let Some(hours) = hours {
        body["hours"] = json!(hours);
    }
    let bytes = serde_json::to_vec(&body)?;
    let (status, answer) = ledger
        .json_request("POST", "v0/sessions", Some(&bytes))
        .map_err(crate::results::plain)?;
    if status != 201 {
        let said = crate::results::refusal(&base.to_string(), status, &answer, "a session");
        return Err(match crate::results::error_message(&answer) {
            Some(message) => anyhow::Error::new(Refused {
                said: said.to_string(),
                answer: format!("{status}: {message}"),
            }),
            None => said,
        });
    }
    let answer: Value = serde_json::from_slice(&answer).context("reading the session")?;
    let text = |name: &str| {
        answer[name]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| anyhow!("{base} answered a session without `{name}`"))
    };
    let token = text("token")?;
    if !is_session_token(&token) {
        return Err(anyhow!("{base} answered a session token that isn't one"));
    }
    let expires = text("expires_at")?;
    let expires_at = hushrun_core::time::Time::parse(&expires)
        .map_err(|_| anyhow!("{base} answered a session whose expires_at doesn't read"))?
        .millis();
    Ok(Session {
        backend: base.to_string(),
        token,
        repository: text("repository")?,
        agent: text("agent")?,
        expires_at,
        source: source.to_string(),
    })
}

/// The server's refusal of a session: how `login --session` says it, and its answer in its own
/// words, `403: <message>`.
#[derive(Debug)]
struct Refused {
    said: String,
    answer: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

impl std::error::Error for Refused {}

/// \[ADR 0185\] What is said of a Cursor ID token that names no team (C-142), before any server
/// is asked: a session is had for a team an org linked, and a personal account has none.
pub const NO_TEAM: &str = "Cursor's ID token names no team, so a personal Cursor account can't be linked: a person stores the string `hushrun token create --agent cursor` prints as the secret HUSHRUN_AGENT in the Cursor environment's settings";

/// \[ADR 0185\] Cursor minted an ID token that names no team.
#[derive(Debug)]
struct NoTeam;

impl std::fmt::Display for NoTeam {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(NO_TEAM)
    }
}

impl std::error::Error for NoTeam {}

/// Whether a JWT's payload, read without verifying it, names a team (`team_id`, not empty);
/// `None` when the payload doesn't read as a JSON object, which the server then judges.
fn names_team(token: &str) -> Option<bool> {
    let claims = claims(token)?;
    let claims = claims.as_object()?;
    Some(
        claims
            .get("team_id")
            .is_some_and(|team| !team.is_null() && team.as_str() != Some("")),
    )
}

/// \[ADR 0141\] Why a Cursor cloud agent got no session (C-142).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoSession {
    /// What was tried, and what came of it.
    pub why: String,
    /// Its words say what to do: the server's refusal, in words of its own, or \[ADR 0185\] a
    /// token that names no team.
    pub tells_what_to_do: bool,
}

/// \[ADR 0141\] In a Cursor cloud agent's sandbox, with no session for `base` yet, gets one and
/// saves it: Cursor's ID token buys it with no secret in the sandbox. `Ok(None)` outside one. When
/// it asked and got none, why: the socket's failure or the server's refusal, which the lines that
/// find no credential show (C-142), while the run goes on as it would have.
///
/// \[ADR 0185\] One at a time: `sessions.json`'s lock is held from the read that finds none to the
/// save, so runs started together mint one ID token and make one session, and the others read it.
pub fn for_cursor(
    env: &hushrun_ci::Env,
    base: &LedgerUrl,
    now_ms: i64,
) -> Result<Option<Session>, NoSession> {
    if hushrun_ci::sandbox(env).map(|p| p.id) != Some("cursor-cloud") {
        return Ok(None);
    }
    let origin = credentials::origin(base);
    let path = path();
    let _lock = path.as_deref().and_then(|path| {
        lock_sessions(path)
            .map_err(|err| tracing::debug!("{err:#}"))
            .ok()
    });
    if let Some(session) = path
        .as_deref()
        .and_then(|path| load_at(path, &origin, now_ms))
    {
        return Ok(Some(session));
    }
    match obtain(env, base, None, None) {
        Ok(session) => {
            let saved = match path.as_deref() {
                Some(path) => save_locked(path, &origin, &session),
                None => Err(anyhow!("there is no configuration directory")),
            };
            if let Err(err) = saved {
                tracing::debug!("keeping the session: {err:#}");
            }
            Ok(Some(session))
        }
        Err(err) => {
            tracing::debug!("a session for Cursor's cloud agent: {err:#}");
            if err.is::<NoTeam>() {
                return Err(NoSession {
                    why: NO_TEAM.to_string(),
                    tells_what_to_do: true,
                });
            }
            let refused = err.downcast_ref::<Refused>();
            Err(NoSession {
                why: format!(
                    "Cursor's ID token ({CURSOR_SOCKET}) got no session: {}",
                    refused.map_or_else(|| format!("{err:#}"), |r| r.answer.clone())
                ),
                tells_what_to_do: refused.is_some(),
            })
        }
    }
}

// --- Cursor's socket ----------------------------------------------------------------------------

/// The socket Cursor gives a cloud agent, which mints its ID tokens.
pub const CURSOR_SOCKET: &str = "CURSOR_AGENT_SOCKET";

/// \[ADR 0185\] How long minting an ID token may take, its retries' waits included.
const MINT_BUDGET: Duration = Duration::from_secs(10);

/// \[ADR 0185\] How many times a mint is asked again after the first, at most.
const MINT_RETRIES: usize = 2;

/// \[ADR 0185\] What a retry waits when the answer names no `Retry-After`, or the socket isn't
/// there yet.
const MINT_RETRY_WAIT: Duration = Duration::from_millis(500);

/// A Cursor ID token for `audience`, from the cache while it is good for another minute, else
/// minted over `socket` with `POST /v1/tokens/oidc` and cached until it expires.
///
/// \[ADR 0185\] One at a time: `<cache dir>/cursor-oidc.lock` is held from reading the cache to
/// writing it, so processes started together mint once and the others read what it cached.
pub fn cursor_token(socket: &str, audience: &str) -> anyhow::Result<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    cursor_token_in(
        crate::context::cache_dir().as_deref(),
        socket,
        audience,
        now,
    )
}

fn cursor_token_in(
    cache_dir: Option<&Path>,
    socket: &str,
    audience: &str,
    now: i64,
) -> anyhow::Result<String> {
    let Some(dir) = cache_dir else {
        return Ok(mint(socket, audience)?.token);
    };
    let _lock = lock_file(&dir.join("cursor-oidc.lock"))
        .map_err(|err| tracing::debug!("locking Cursor's ID token's cache: {err}"))
        .ok();
    let path = dir.join("cursor-oidc.json");
    if let Some(cached) = cached_token(&path, audience, now) {
        return Ok(cached);
    }
    let minted = mint(socket, audience)?;
    if let Some(exp) = minted.expires_at.or_else(|| expiry(&minted.token)) {
        let entry = json!({"audience": audience, "token": minted.token, "exp": exp});
        if let Err(err) = write_private(&path, &serde_json::to_vec(&entry)?) {
            tracing::debug!("caching Cursor's ID token: {err:#}");
        }
    }
    Ok(minted.token)
}

fn cached_token(path: &Path, audience: &str, now: i64) -> Option<String> {
    let entry: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (entry["audience"].as_str() == Some(audience) && entry["exp"].as_i64()? > now + 60)
        .then(|| entry["token"].as_str().map(str::to_string))
        .flatten()
}

/// A JWT's claims, read without verifying it: only for the cache's lifetime, and whether it names
/// a team. Never printed.
fn claims(token: &str) -> Option<Value> {
    use base64::Engine as _;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

/// A JWT's `exp`, read without verifying it: only the cache's lifetime.
fn expiry(token: &str) -> Option<i64> {
    claims(token)?["exp"].as_i64()
}

/// The answer's `expires_at`, in seconds since the epoch: a number of seconds (or of
/// milliseconds, when it is that large), or an RFC 3339 time.
fn expires_at(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => {
            let n = number.as_i64()?;
            Some(if n > 100_000_000_000 { n / 1000 } else { n })
        }
        Value::String(text) => match text.trim().parse::<i64>() {
            Ok(n) => expires_at(&json!(n)),
            Err(_) => Some(hushrun_core::time::Time::parse(text.trim()).ok()?.millis() / 1000),
        },
        _ => None,
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".cursor-oidc-{}.tmp", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut out = credentials::create_private(&temp)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    Ok(written?)
}

/// What Cursor's socket minted.
#[derive(Debug, PartialEq, Eq)]
struct Minted {
    token: String,
    /// The answer's `expires_at`, in seconds since the epoch, when it reads.
    expires_at: Option<i64>,
}

/// One answer of Cursor's socket.
#[derive(Debug)]
struct Answer {
    status: u16,
    retry_after: Option<Duration>,
    body: String,
}

/// Why Cursor's socket gave no answer.
#[derive(Debug)]
enum NoAnswer {
    /// The socket isn't there, or nothing listens on it yet: as right after the agent boots.
    Missing(anyhow::Error),
    Other(anyhow::Error),
}

/// \[ADR 0185\] `POST /v1/tokens/oidc` `{"aud"}` over the unix socket at `socket`: the answer's
/// `token`, and its `expires_at`. A 429, 503, 500, 502 or 504, or a socket that isn't there yet,
/// is asked again, twice at most, after its `Retry-After` (else half a second), within 10 s in
/// all; anything else that isn't a 2xx is said with its `error` code.
fn mint(socket: &str, audience: &str) -> anyhow::Result<Minted> {
    mint_with(
        socket,
        audience,
        std::time::Instant::now() + MINT_BUDGET,
        &mut std::thread::sleep,
    )
}

fn mint_with(
    socket: &str,
    audience: &str,
    deadline: std::time::Instant,
    sleep: &mut dyn FnMut(Duration),
) -> anyhow::Result<Minted> {
    let mut retries = 0;
    loop {
        let (failed, wait) = match ask(socket, audience, deadline) {
            Ok(answer) if (200..300).contains(&answer.status) => return minted(&answer.body),
            Ok(answer) if matches!(answer.status, 429 | 500 | 502 | 503 | 504) => {
                let wait = answer.retry_after.unwrap_or(MINT_RETRY_WAIT);
                (refusal(&answer), wait)
            }
            Ok(answer) => return Err(refusal(&answer)),
            Err(NoAnswer::Missing(err)) => (err, MINT_RETRY_WAIT),
            Err(NoAnswer::Other(err)) => return Err(err),
        };
        if retries == MINT_RETRIES || std::time::Instant::now() + wait >= deadline {
            return Err(failed);
        }
        retries += 1;
        sleep(wait);
    }
}

/// What a socket's answer that isn't a 2xx says: its status and, when the body names one, its
/// `error` code, a fixed word that is never a secret.
fn refusal(answer: &Answer) -> anyhow::Error {
    if answer.status == 403 {
        return anyhow!("Cursor refused to mint an ID token (403)");
    }
    match error_code(&answer.body) {
        Some(code) => anyhow!(
            "Cursor's socket answered {} ({code}) for an ID token",
            answer.status
        ),
        None => anyhow!("Cursor's socket answered {} for an ID token", answer.status),
    }
}

/// The body's `error` (or `error.code`), when it is one word of letters, digits, `_`, `-` and `.`:
/// anything else isn't shown.
fn error_code(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body.trim()).ok()?;
    let code = match &value["error"] {
        Value::String(code) => code.as_str(),
        Value::Object(error) => error.get("code")?.as_str()?,
        _ => return None,
    };
    (!code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    .then(|| code.to_string())
}

/// A 2xx answer's `token`, which must look like a JWT, and its `expires_at`.
fn minted(body: &str) -> anyhow::Result<Minted> {
    let value: Value =
        serde_json::from_str(body.trim()).context("reading Cursor's socket's answer")?;
    let token = value["token"]
        .as_str()
        .filter(|token| token.split('.').count() == 3)
        .ok_or_else(|| anyhow!("Cursor's socket answered no ID token"))?;
    Ok(Minted {
        token: token.to_string(),
        expires_at: expires_at(&value["expires_at"]),
    })
}

/// One request, HTTP/1.1 by hand, waiting no later than `deadline`.
#[cfg(unix)]
fn ask(socket: &str, audience: &str, deadline: std::time::Instant) -> Result<Answer, NoAnswer> {
    use std::os::unix::net::UnixStream;
    let connecting = || format!("connecting to Cursor's socket ({CURSOR_SOCKET})");
    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(NoAnswer::Missing(
                anyhow::Error::new(err).context(connecting()),
            ));
        }
        Err(err) => {
            return Err(NoAnswer::Other(
                anyhow::Error::new(err).context(connecting()),
            ));
        }
    };
    let other = |err: anyhow::Error| NoAnswer::Other(err);
    let left = deadline
        .saturating_duration_since(std::time::Instant::now())
        .max(Duration::from_millis(1));
    stream
        .set_read_timeout(Some(left))
        .and_then(|()| stream.set_write_timeout(Some(left)))
        .map_err(|err| other(err.into()))?;
    let body = serde_json::to_vec(&json!({"aud": audience})).map_err(|err| other(err.into()))?;
    let head = format!(
        "POST /v1/tokens/oidc HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // One write: the request whole.
    let mut request = head.into_bytes();
    request.extend_from_slice(&body);
    stream
        .write_all(&request)
        .map_err(|err| other(anyhow::Error::new(err).context("writing to Cursor's socket")))?;
    let mut answer = Vec::new();
    stream
        .take(1 << 20)
        .read_to_end(&mut answer)
        .map_err(|err| other(anyhow::Error::new(err).context("reading Cursor's socket")))?;
    let text = String::from_utf8_lossy(&answer);
    let (head, rest) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| other(anyhow!("Cursor's socket answered no HTTP response")))?;
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| other(anyhow!("Cursor's socket answered no status")))?;
    let header = |name: &str| {
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_string())
        })
    };
    let chunked = header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let retry_after = header("retry-after")
        .and_then(|seconds| seconds.parse::<u64>().ok())
        .map(Duration::from_secs);
    Ok(Answer {
        status,
        retry_after,
        body: if chunked {
            dechunk(rest)
        } else {
            rest.to_string()
        },
    })
}

#[cfg(not(unix))]
fn ask(_socket: &str, _audience: &str, _deadline: std::time::Instant) -> Result<Answer, NoAnswer> {
    Err(NoAnswer::Other(anyhow!("Cursor's socket is a unix socket")))
}

fn dechunk(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if size == 0 || after.len() < size {
            break;
        }
        out.push_str(&after[..size]);
        rest = after[size..].trim_start_matches("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(backend: &str, token: &str, expires_at: i64) -> Session {
        Session {
            backend: backend.to_string(),
            token: token.to_string(),
            repository: "github.com/acme/shop".into(),
            agent: "cursor".into(),
            expires_at,
            source: "Cursor".into(),
        }
    }

    // covers: C-142
    #[test]
    fn sessions_saved_at_the_same_moment_keep_each_others_origins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/sessions.json");
        let threads: Vec<_> = (0..12)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let origin = format!("https://host-{n}.example");
                    save_at(
                        &path,
                        &origin,
                        &session(&format!("{origin}/o/acme"), "hrs_x", 1),
                    )
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap().unwrap();
        }
        assert_eq!(load_from(&path).unwrap().sessions.len(), 12);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Nothing left over.
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty());
    }

    // covers: C-142
    #[test]
    fn an_answer_from_cursors_socket_reads_whole_or_chunked() {
        assert_eq!(
            dechunk("5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"),
            "hello world"
        );
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjQxMDI0NDQ4MDB9.sig";
        assert_eq!(expiry(jwt), Some(4_102_444_800));
        assert_eq!(expiry("nope"), None);
    }

    /// A request read whole: its head, and its body by `Content-Length`.
    #[cfg(unix)]
    fn read_request(stream: &mut std::os::unix::net::UnixStream) -> String {
        let mut seen = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&seen).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if body.len() >= length {
                    return text;
                }
            }
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => return String::from_utf8_lossy(&seen).into_owned(),
                Ok(n) => seen.extend_from_slice(&buf[..n]),
            }
        }
    }

    /// Cursor's socket, as it answered: 400 `invalid_json` unless the request is a POST with a
    /// JSON content type and a body that names `aud`; else each of `answers` in turn, `(status,
    /// header lines, body)`, one per connection, and a 500 once they run out. It serves until
    /// [`stop`] says so, and then gives what each request asked: a test that asks too few times
    /// fails, and one that asks too many gets the 500, never a socket that waits.
    #[cfg(unix)]
    fn socket(
        listener: std::os::unix::net::UnixListener,
        answers: Vec<(u16, &'static str, String)>,
    ) -> std::thread::JoinHandle<Vec<String>> {
        std::thread::spawn(move || {
            let mut answers = answers.into_iter();
            let mut asked = Vec::new();
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                let request = read_request(&mut stream);
                if request == STOP {
                    return asked;
                }
                let (head, sent) = request.split_once("\r\n\r\n").unwrap_or_default();
                let takes = head.starts_with("POST /v1/tokens/oidc ")
                    && head
                        .to_ascii_lowercase()
                        .contains("content-type: application/json")
                    && serde_json::from_str::<Value>(sent).is_ok_and(|v| v["aud"].is_string());
                let (status, headers, body) = match answers.next() {
                    _ if !takes => (400, "", r#"{"error":"invalid_json"}"#.to_string()),
                    Some(answer) => answer,
                    None => (500, "", r#"{"error":"asked_too_often"}"#.to_string()),
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                asked.push(request);
            }
        })
    }

    /// What tells [`socket`] to stop.
    #[cfg(unix)]
    const STOP: &str = "STOP\r\n\r\n";

    /// Stops the socket at `path`; what each request asked.
    #[cfg(unix)]
    fn stop(path: &Path, server: std::thread::JoinHandle<Vec<String>>) -> Vec<String> {
        let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
        stream.write_all(STOP.as_bytes()).unwrap();
        drop(stream);
        server.join().unwrap()
    }

    #[cfg(unix)]
    fn token_answer(token: &str, expires_at: i64) -> (u16, &'static str, String) {
        (
            200,
            "",
            format!(r#"{{"token":"{token}","expires_at":{expires_at}}}"#),
        )
    }

    #[cfg(unix)]
    fn error_answer(status: u16, headers: &'static str, code: &str) -> (u16, &'static str, String) {
        (status, headers, format!(r#"{{"error":"{code}"}}"#))
    }

    /// A deadline 10 s away, which no test waits for: its waits are recorded, not slept.
    fn far() -> std::time::Instant {
        std::time::Instant::now() + MINT_BUDGET
    }

    // covers: C-142
    #[cfg(unix)]
    #[test]
    fn cursors_socket_mints_a_token_for_the_audience() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor.sock");
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![token_answer("aaa.bbb.ccc", 1_785_500_000)],
        );
        let minted = mint(path.to_str().unwrap(), "https://api.hushrun.com").unwrap();
        assert_eq!(
            minted,
            Minted {
                token: "aaa.bbb.ccc".into(),
                expires_at: Some(1_785_500_000)
            }
        );
        let request = stop(&path, server).remove(0);
        assert!(
            request.starts_with("POST /v1/tokens/oidc HTTP/1.1"),
            "{request}"
        );
        assert!(
            request.ends_with(r#"{"aud":"https://api.hushrun.com"}"#),
            "{request}"
        );
    }

    // covers: C-142
    #[cfg(unix)]
    #[test]
    fn a_busy_socket_is_asked_again_after_its_retry_after_twice_at_most() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor.sock");
        let socket_path = path.to_str().unwrap().to_string();
        let mut waits = Vec::new();

        // A 429 that says to wait a second: one wait of a second, then the token.
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![
                error_answer(429, "Retry-After: 1\r\n", "rate_limited"),
                token_answer("aaa.bbb.ccc", 1_785_500_000),
            ],
        );
        let minted = mint_with(&socket_path, "https://a", far(), &mut |d| waits.push(d)).unwrap();
        assert_eq!(minted.token, "aaa.bbb.ccc");
        assert_eq!(waits, [Duration::from_secs(1)]);
        assert_eq!(stop(&path, server).len(), 2);

        // 503, 500, 502, 504 with no Retry-After: half a second each, and three asks in all.
        for status in [503, 500, 502, 504] {
            std::fs::remove_file(&path).unwrap();
            waits.clear();
            let server = socket(
                UnixListener::bind(&path).unwrap(),
                vec![error_answer(status, "", "saturated"); 3],
            );
            let err = mint_with(&socket_path, "https://a", far(), &mut |d| waits.push(d))
                .unwrap_err()
                .to_string();
            assert_eq!(
                err,
                format!("Cursor's socket answered {status} (saturated) for an ID token")
            );
            assert_eq!(waits, [MINT_RETRY_WAIT, MINT_RETRY_WAIT]);
            assert_eq!(stop(&path, server).len(), 3);
        }

        // A Retry-After past the 10 s isn't waited for.
        std::fs::remove_file(&path).unwrap();
        waits.clear();
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![error_answer(429, "Retry-After: 30\r\n", "rate_limited")],
        );
        let err = mint_with(&socket_path, "https://a", far(), &mut |d| waits.push(d)).unwrap_err();
        assert!(err.to_string().contains("429 (rate_limited)"), "{err}");
        assert!(waits.is_empty());
        assert_eq!(stop(&path, server).len(), 1);
    }

    // covers: C-142
    #[cfg(unix)]
    #[test]
    fn a_403_and_a_bad_request_are_said_at_once_with_their_code() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor.sock");
        let socket_path = path.to_str().unwrap().to_string();
        let mut waits = Vec::new();
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![error_answer(403, "", "forbidden")],
        );
        let err = mint_with(&socket_path, "https://a", far(), &mut |d| waits.push(d)).unwrap_err();
        assert_eq!(err.to_string(), "Cursor refused to mint an ID token (403)");
        assert!(waits.is_empty());
        assert_eq!(stop(&path, server).len(), 1);

        std::fs::remove_file(&path).unwrap();
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![error_answer(400, "", "invalid_aud")],
        );
        let err = mint_with(&socket_path, "https://a", far(), &mut |d| waits.push(d)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Cursor's socket answered 400 (invalid_aud) for an ID token"
        );
        assert!(waits.is_empty());
        assert_eq!(stop(&path, server).len(), 1);
    }

    // covers: C-142
    #[cfg(unix)]
    #[test]
    fn a_socket_that_isnt_there_yet_is_asked_again() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor.sock");
        let socket_path = path.to_str().unwrap().to_string();
        let mut server = None;
        let mut waits = Vec::new();
        // The socket comes while the first retry waits.
        let minted = mint_with(&socket_path, "https://a", far(), &mut |d| {
            waits.push(d);
            if server.is_none() {
                server = Some(socket(
                    UnixListener::bind(&path).unwrap(),
                    vec![token_answer("aaa.bbb.ccc", 1_785_500_000)],
                ));
            }
        })
        .unwrap();
        assert_eq!(minted.token, "aaa.bbb.ccc");
        assert_eq!(waits, [MINT_RETRY_WAIT]);
        assert_eq!(stop(&path, server.unwrap()).len(), 1);

        // One that never comes: three tries, then why.
        let gone = dir.path().join("gone.sock");
        waits.clear();
        let err = mint_with(gone.to_str().unwrap(), "https://a", far(), &mut |d| {
            waits.push(d)
        })
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("connecting to Cursor's socket"),
            "{err:#}"
        );
        assert_eq!(waits, [MINT_RETRY_WAIT, MINT_RETRY_WAIT]);
    }

    // covers: C-142
    #[test]
    fn only_an_error_code_that_is_one_word_is_shown() {
        assert_eq!(
            error_code(r#"{"error":"invalid_json","usage":"POST …"}"#).as_deref(),
            Some("invalid_json")
        );
        assert_eq!(
            error_code(r#"{"error":{"code":"rate_limited","message":"x"}}"#).as_deref(),
            Some("rate_limited")
        );
        for body in [
            r#"{"error":"has a space"}"#,
            r#"{"error":"eyJhbGciOiJSUzI1NiJ9.eyJ4Ijoi/eSJ9.c2ln+"}"#,
            r#"{"error":""}"#,
            r#"{"message":"no code"}"#,
            "not json",
        ] {
            assert_eq!(error_code(body), None, "{body}");
        }
        let long = format!(r#"{{"error":"{}"}}"#, "a".repeat(65));
        assert_eq!(error_code(&long), None);
        // Without a code, the line is as it was.
        let answer = Answer {
            status: 502,
            retry_after: None,
            body: "<html>bad gateway</html>".into(),
        };
        assert_eq!(
            refusal(&answer).to_string(),
            "Cursor's socket answered 502 for an ID token"
        );
    }

    // covers: C-142
    #[cfg(unix)]
    #[test]
    fn the_cache_keeps_a_token_until_the_answers_expires_at() {
        use std::os::unix::net::UnixListener;
        // exp in 2099, but the answer says it ends in 30 s.
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJleHAiOjQxMDI0NDQ4MDB9.sig";
        let now = 1_785_500_000;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursor.sock");
        let server = socket(
            UnixListener::bind(&path).unwrap(),
            vec![token_answer(jwt, now + 30), token_answer(jwt, now + 300)],
        );
        let cache = dir.path().join("cache");
        let socket_path = path.to_str().unwrap();
        let ask = || cursor_token_in(Some(&cache), socket_path, "https://a", now).unwrap();
        // Good for less than another minute: the next asks again.
        assert_eq!(ask(), jwt);
        assert_eq!(ask(), jwt);
        // Good for 5 minutes: the next reads the cache.
        assert_eq!(ask(), jwt);
        assert_eq!(stop(&path, server).len(), 2);
        let entry: Value =
            serde_json::from_slice(&std::fs::read(cache.join("cursor-oidc.json")).unwrap())
                .unwrap();
        assert_eq!(entry["exp"], now + 300);
    }

    // covers: C-142
    #[test]
    fn expires_at_reads_as_seconds_milliseconds_or_a_time() {
        assert_eq!(expires_at(&json!(1_785_500_000)), Some(1_785_500_000));
        assert_eq!(
            expires_at(&json!(1_785_500_000_123_i64)),
            Some(1_785_500_000)
        );
        assert_eq!(expires_at(&json!("1785500000")), Some(1_785_500_000));
        assert_eq!(
            expires_at(&json!("2026-07-31T12:13:20Z")),
            Some(1_785_500_000)
        );
        assert_eq!(expires_at(&json!("soon")), None);
        assert_eq!(expires_at(&Value::Null), None);
    }

    // covers: C-142
    #[test]
    fn a_token_names_a_team_only_with_a_team_id() {
        // {"exp":4070908800,"team_id":"team_1"}
        let team = "h.eyJleHAiOjQwNzA5MDg4MDAsInRlYW1faWQiOiJ0ZWFtXzEifQ.s";
        // {"exp":4070908800}
        let personal = "h.eyJleHAiOjQwNzA5MDg4MDB9.s";
        assert_eq!(names_team(team), Some(true));
        assert_eq!(names_team(personal), Some(false));
        assert_eq!(names_team("aaa.bbb.ccc"), None);
        assert_eq!(names_team("nope"), None);
    }
}
