//! B-26: the relay's requests to the org's shared store of build blocks (the build protocol), and to the
//! object store its links point at. Every answer is sorted into what the relay does next by one
//! function, [`Failure`]'s kind: a server that can't be reached (the run may go on offline), a
//! refusal of the caller (401, 403 or 404 in the middle of a run stop sharing for the run), or a
//! failure that may pass (5xx, 429, a word this version doesn't know).

use std::time::Duration;

use futures_util::StreamExt as _;
use serde::Serialize;

/// ADR 0144: the longest a request to the backend or the object store waits on a server that
/// sends nothing, by default: each byte that comes starts it again, so a slow answer is waited
/// for and only a server that stopped answering is a failure. How long an answer takes, on its
/// own, never makes it one.
pub(crate) const SILENCE: Duration = Duration::from_secs(30);
use serde::de::DeserializeOwned;

/// Why a request didn't give an answer to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The server or the object store couldn't be reached, or sent nothing for the request's
    /// silence (ADR 0144).
    Unreachable(String),
    /// 401, 403 or 404: the caller is refused (a removed member, a revoked machine, sharing
    /// turned off). The status and the error's code.
    Refused(u16, Option<String>),
    /// Anything else: a server's failure, a body that isn't the answer, another status.
    Failed(String),
}

impl Failure {
    pub(crate) fn line(&self) -> String {
        match self {
            Failure::Unreachable(why) | Failure::Failed(why) => why.clone(),
            // B-49: a GitLab job withdrawn for a second key.
            Failure::Refused(status, Some(code)) if code == "job_withdrawn" => format!(
                "answered {status} {code}: a request with another key carried this job's ID token, so the backend withdrew the job: nothing it wrote is served, and its later runs are refused too"
            ),
            Failure::Refused(status, Some(code)) => format!("answered {status} {code}"),
            Failure::Refused(status, None) => format!("answered {status}"),
        }
    }
}

/// What the server answered a request, whatever its status.
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
    /// The `Date` header, in milliseconds since the epoch.
    pub(crate) date_ms: Option<u64>,
    /// The `Retry-After` header, in seconds.
    pub(crate) retry_after: Option<Duration>,
}

impl Reply {
    /// The error's code, `{"error": {"code"}}`, when the body says one.
    pub(crate) fn code(&self) -> Option<String> {
        serde_json::from_slice::<serde_json::Value>(&self.body)
            .ok()
            .and_then(|v| v["error"]["code"].as_str().map(str::to_string))
    }
}

/// An answer, with the server's date (the `Date` header, in milliseconds since the epoch).
pub(crate) struct Answered<T> {
    pub(crate) body: T,
    pub(crate) date_ms: Option<u64>,
}

/// The relay's HTTP client: the org's base URL and its bearer token. The token goes only to the
/// base's origin; a link to the object store carries only its own headers.
pub(crate) struct Client {
    http: reqwest::Client,
    base: String,
    credential: super::credential::Credential,
    /// The run is a CI job's (B-31).
    in_ci: bool,
}

fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

impl Client {
    pub(crate) fn new(
        base: &str,
        credential: super::credential::Credential,
        in_ci: bool,
    ) -> Result<Client, String> {
        install_crypto_provider();
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            // ADR 0144: every read, a download's included, waits at most this on a server that
            // sends nothing; a request's own silence can be shorter.
            .read_timeout(SILENCE)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("hushrun/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|err| format!("building the HTTP client: {err}"))?;
        Ok(Client {
            http,
            base: base.trim_end_matches('/').to_string(),
            credential,
            in_ci,
        })
    }

    /// B-31: whether this client's requests say they come from CI: a CI job's whose credential
    /// is a token (`hushrun_core::blocks::CI_HEADER`), as its results lookup says too. A job's
    /// own ID token says who it is by itself.
    fn says_ci(&self) -> bool {
        self.in_ci
            && matches!(
                self.credential,
                super::credential::Credential::Token(_) | super::credential::Credential::Proxy(_)
            )
    }

    /// Whether the run's credential is a CI job's own ID token (B-31): what a server trusts
    /// a job by, and what a block bound to a job's folders is offered on (B-24).
    pub(crate) fn is_a_jobs_id_token(&self) -> bool {
        self.credential.is_a_jobs_id_token()
    }

    /// What tells this client's credential apart, never the secret.
    pub(crate) fn fingerprint(&self) -> String {
        self.credential.fingerprint()
    }

    /// B-31: no ID token is minted from the start of a command's end wait to its check's end.
    pub(crate) fn ending(&self, ending: bool) {
        self.credential.ending(ending);
    }

    /// B-49: whether the credential is a GitLab job's.
    pub(crate) fn is_gitlab_job(&self) -> bool {
        matches!(self.credential, super::credential::Credential::GitlabJob(_))
    }

    /// B-49: whether an upload begun now can be finished with this credential.
    pub(crate) fn can_begin(&self) -> bool {
        self.credential.can_begin(std::time::SystemTime::now())
    }

    /// `POST {base}/{path}` with `body`, waiting at most `silence` on a server that sends nothing
    /// (ADR 0144); one more try after a 503 or 429 whose
    /// `Retry-After` fits, or a connection that failed at once (every request may be sent again).
    pub(crate) async fn post<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        silence: Duration,
        signature: Option<String>,
    ) -> Result<Answered<R>, Failure> {
        let bytes = serde_json::to_vec(body).map_err(|e| Failure::Failed(e.to_string()))?;
        self.post_bytes(path, bytes, silence, signature).await
    }

    /// [`Client::post`] of a body already serialized: what a signature covers.
    pub(crate) async fn post_bytes<R: DeserializeOwned>(
        &self,
        path: &str,
        bytes: Vec<u8>,
        silence: Duration,
        signature: Option<String>,
    ) -> Result<Answered<R>, Failure> {
        let url = format!("{}/{path}", self.base);
        let reply = self.post_raw(path, bytes, silence, signature).await?;
        match reply.status {
            200..=299 => serde_json::from_slice(&reply.body)
                .map(|body| Answered {
                    body,
                    date_ms: reply.date_ms,
                })
                .map_err(|err| Failure::Failed(format!("{url}: the answer isn't one: {err}"))),
            401 | 403 | 404 | 405 => Err(Failure::Refused(reply.status, reply.code())),
            status => Err(Failure::Failed(format!("{url}: answered {status}"))),
        }
    }

    /// `POST {base}/{path}` of `bytes`, waiting at most `silence` on a server that sends nothing
    /// and however long one that answers takes (ADR 0144), with the credential and the headers
    /// every build request carries: whatever status the server answers, with its body. A 401 to
    /// an ID token is tried once more with a fresh one; a 503 or 429 whose `Retry-After` fits, or
    /// a connection that failed at once, once more (every request may be sent again). `Err` only
    /// when no answer came.
    pub(crate) async fn post_raw(
        &self,
        path: &str,
        bytes: Vec<u8>,
        silence: Duration,
        signature: Option<String>,
    ) -> Result<Reply, Failure> {
        let url = format!("{}/{path}", self.base);
        let silent = || {
            Failure::Unreachable(format!(
                "{url}: no answer, and nothing for {}s",
                silence.as_secs_f32()
            ))
        };
        let mut tries = 0;
        // The token a 401 refused: never sent again.
        let mut refused: Option<String> = None;
        loop {
            tries += 1;
            // B-31: a token to mint is waited for until its mint ends.
            let token = self
                .credential
                .authorization(&self.http, refused.as_deref())
                .await?;
            let mut request = self
                .http
                .post(&url)
                .header("content-type", "application/json")
                .body(bytes.clone());
            // ADR 0193: none where the sandbox's network adds it.
            if let Some(token) = &token {
                request = request.bearer_auth(token);
            }
            if let Some(signature) = &signature {
                request = request.header("hushrun-signature", signature);
            }
            // B-49: a GitLab job signs every request with its key, `open` first.
            for (name, value) in self.credential.job_headers(path, &bytes) {
                request = request.header(name, value);
            }
            if self.says_ci() {
                request = request.header(hushrun_core::blocks::CI_HEADER, "1");
            }
            // The answer's head: nothing for `silence`, and the server stopped answering.
            let response = match tokio::time::timeout(silence, request.send()).await {
                Err(_) => return Err(silent()),
                Ok(Ok(response)) => response,
                Ok(Err(err)) => {
                    if tries < 2 && err.is_connect() && !err.is_timeout() {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        continue;
                    }
                    return Err(Failure::Unreachable(format!("{url}: {}", chain(&err))));
                }
            };
            let status = response.status().as_u16();
            let date_ms = response
                .headers()
                .get("date")
                .and_then(|v| v.to_str().ok())
                .and_then(http_date_ms);
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            // The body, each piece within `silence` of the one before.
            let mut body = Vec::new();
            let mut pieces = response.bytes_stream();
            loop {
                match tokio::time::timeout(silence, pieces.next()).await {
                    Err(_) => return Err(silent()),
                    Ok(None) => break,
                    Ok(Some(Ok(piece))) => body.extend_from_slice(&piece),
                    Ok(Some(Err(err))) => {
                        return Err(Failure::Unreachable(format!("{url}: {}", chain(&err))));
                    }
                }
            }
            let reply = Reply {
                status,
                body,
                date_ms,
                retry_after,
            };
            match status {
                // An ID token the backend no longer takes: mint a fresh one and try once more.
                401 if refused.is_none() && self.credential.renews() => {
                    refused = token;
                    tries -= 1;
                }
                // The server's own word for when to ask again, when it is within the silence:
                // the answer, not this machine's speed, decides.
                429 | 503 if tries < 2 => {
                    let wait = retry_after.unwrap_or(Duration::from_secs(1));
                    if wait >= silence {
                        return Ok(reply);
                    }
                    tokio::time::sleep(wait).await;
                }
                _ => return Ok(reply),
            }
        }
    }

    /// \[ADR 0202\] `POST {base}/{path}` with `body`, as [`Client::post_raw`] sends it (the
    /// credential and the headers every build request carries), whose answer's body is read by
    /// the caller as it comes: a pack. Its head waits at most `silence`, and each piece of the
    /// body the client's own read timeout. A connection that failed at once is tried once more.
    pub(crate) async fn post_for_body<B: Serialize>(
        &self,
        path: &str,
        body: &B,
        silence: Duration,
    ) -> Result<reqwest::Response, Failure> {
        let bytes = serde_json::to_vec(body).map_err(|e| Failure::Failed(e.to_string()))?;
        let url = format!("{}/{path}", self.base);
        let mut tries = 0;
        loop {
            tries += 1;
            let token = self.credential.authorization(&self.http, None).await?;
            let mut request = self
                .http
                .post(&url)
                .header("content-type", "application/json")
                .body(bytes.clone());
            if let Some(token) = &token {
                request = request.bearer_auth(token);
            }
            for (name, value) in self.credential.job_headers(path, &bytes) {
                request = request.header(name, value);
            }
            if self.says_ci() {
                request = request.header(hushrun_core::blocks::CI_HEADER, "1");
            }
            match tokio::time::timeout(silence, request.send()).await {
                Err(_) => {
                    return Err(Failure::Unreachable(format!(
                        "{url}: no answer, and nothing for {}s",
                        silence.as_secs_f32()
                    )));
                }
                Ok(Ok(response)) => return Ok(response),
                Ok(Err(err)) if tries < 2 && err.is_connect() && !err.is_timeout() => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Ok(Err(err)) => {
                    return Err(Failure::Unreachable(format!("{url}: {}", chain(&err))));
                }
            }
        }
    }

    /// The bearer token this client's requests carry now (B-31: an ID token minted for the org's
    /// URL, once its mint ends): what the backend's registry takes as a password, for the same
    /// caller.
    pub(crate) async fn bearer_now(&self) -> Result<String, Failure> {
        self.credential.bearer(&self.http, None).await
    }

    /// The object store's request for a link, the token never sent.
    pub(crate) fn link(
        &self,
        link: &hushrun_core::blocks::Link,
    ) -> Option<reqwest::RequestBuilder> {
        if matches!(self.credential, super::credential::Credential::Nothing) {
            return None;
        }
        let method = reqwest::Method::from_bytes(link.method.as_bytes()).ok()?;
        let mut request = self.http.request(method, &link.url);
        for (name, value) in &link.headers {
            request = request.header(name, value);
        }
        Some(request)
    }
}

/// An error and its sources.
pub(crate) fn chain(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(next) = source {
        let more = next.to_string();
        if !text.contains(&more) {
            text.push_str(": ");
            text.push_str(&more);
        }
        source = next.source();
    }
    text
}

/// An HTTP date (RFC 2822 form, as servers send it) in milliseconds since the epoch.
fn http_date_ms(text: &str) -> Option<u64> {
    let when = jiff::fmt::rfc2822::parse(text.trim()).ok()?.timestamp();
    u64::try_from(when.as_millisecond()).ok()
}
