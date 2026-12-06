//! The registry client (§11.5): `oci-client` for manifests, blob checks and blob streaming,
//! and hushrun's own requests where `oci-client` falls short:
//!
//! - cross-repository mounts, whose token needs pull scope on the source repository, and
//!   whose `202 Accepted` means "upload instead" (A-2);
//! - manifest pushes, to check the `Docker-Content-Digest` the registry reports;
//! - \[K-14\] chunked blob uploads (POST, PATCH each chunk, PUT with the digest), for a registry
//!   that takes at most so many bytes per request, as hushrun's own does
//!   ([`OciRegistry::chunked`]). Every other registry gets one streamed PUT per blob, as before;
//! - \[ADR 0196\] blob downloads, whole or a range, whose redirects it follows itself: a redirect
//!   to another host (object storage) is asked without the registry's credential and with the
//!   same `Range`, and when that host can't be connected to, the blob is asked of the registry
//!   again with [`LAYER_STREAM`], as is every blob of that registry after it.
//!
//! HTTPS only, except for hosts given as insecure (tests).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use hushrun_core::digest::Digest;
use oci_client::client::{ClientConfig, ClientProtocol};
use oci_client::errors::OciDistributionError;
use oci_client::manifest::OciDescriptor;
use oci_client::secrets::RegistryAuth;
use oci_client::{Client, Reference};
use sha2::{Digest as _, Sha256};

use crate::copy::media_type_of;
use crate::credentials::{Credential, DockerConfig};
use crate::registry::{
    ArtifactError, BlobStream, Descriptor, MANIFEST_TYPES, Manifest, Mount, Ranged, Registry,
    Repository,
};

/// \[ADR 0196\] The header that asks hushrun's registry to send a blob itself, never redirecting
/// its GET to the object store.
pub const LAYER_STREAM: &str = "Hushrun-Layer-Stream";
/// The most redirects one blob's GET follows, as reqwest's own policy.
const REDIRECTS_MOST: usize = 10;

/// What a host's authentication challenge was answered with, kept so later requests send it at
/// once.
#[derive(Debug, Clone)]
enum Granted {
    Bearer(String),
    /// The host's credential, as HTTP Basic.
    Basic,
}

pub struct OciRegistry {
    client: Client,
    http: reqwest::Client,
    config: DockerConfig,
    insecure: Vec<String>,
    credentials: Mutex<BTreeMap<String, Credential>>,
    /// How hushrun's own requests authenticate, by host and scopes.
    tokens: Mutex<BTreeMap<(String, String), Granted>>,
    /// \[ADR 0196\] Blob downloads: no total timeout, and redirects followed by hand.
    blobs: reqwest::Client,
    /// \[ADR 0196\] The registries whose redirects lead where this machine can't connect, by
    /// host, with the host that couldn't be reached: one home for the state, set once, read by
    /// every blob download, which then asks the registry to send the blob itself.
    detours: Mutex<BTreeMap<String, String>>,
    /// \[K-14\] Blobs go up in requests of at most this many bytes, else in one PUT.
    chunk_bytes: Option<usize>,
    /// Where a line for a person goes.
    tell: Arc<dyn Fn(&str) + Send + Sync>,
}

impl std::fmt::Debug for OciRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OciRegistry")
            .field("insecure", &self.insecure)
            .finish_non_exhaustive()
    }
}

impl OciRegistry {
    pub fn new(config: DockerConfig, insecure: Vec<String>) -> Result<OciRegistry, ArtifactError> {
        crate::install_crypto_provider();
        let client = Client::new(ClientConfig {
            protocol: if insecure.is_empty() {
                ClientProtocol::Https
            } else {
                ClientProtocol::HttpsExcept(insecure.clone())
            },
            // One streamed PUT per blob with its length: no per-chunk requests, and memory
            // stays bounded whatever the layer size (A-2).
            use_monolithic_push: true,
            connect_timeout: Some(Duration::from_secs(10)),
            read_timeout: Some(Duration::from_secs(60)),
            ..ClientConfig::default()
        });
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| ArtifactError::Network(format!("building the HTTP client: {e}")))?;
        // A layer of gigabytes takes longer than any total timeout: only a stall fails it.
        let blobs = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ArtifactError::Network(format!("building the HTTP client: {e}")))?;
        Ok(OciRegistry {
            client,
            http,
            config,
            insecure,
            credentials: Mutex::new(BTreeMap::new()),
            tokens: Mutex::new(BTreeMap::new()),
            blobs,
            detours: Mutex::new(BTreeMap::new()),
            chunk_bytes: None,
            tell: Arc::new(|line| eprintln!("hushrun: {line}")),
        })
    }

    /// Hands each line for a person to `tell` instead of printing it on stderr after `hushrun: `.
    pub fn telling(mut self, tell: impl Fn(&str) + Send + Sync + 'static) -> OciRegistry {
        self.tell = Arc::new(tell);
        self
    }

    /// \[K-14\] Uploads every blob in requests of at most `bytes` bytes (at least one): a POST
    /// that opens the upload, a PATCH per chunk, and a PUT with the digest that closes it. For a
    /// registry that refuses a larger request, as hushrun's does (16 MiB).
    pub fn chunked(mut self, bytes: u64) -> OciRegistry {
        self.chunk_bytes = Some(usize::try_from(bytes.max(1)).unwrap_or(usize::MAX));
        self
    }

    /// \[B-70\] Uses `credential` for `host`, whatever the Docker configuration says of it.
    pub fn give(&self, host: &str, credential: Credential) {
        self.credentials
            .lock()
            .expect("lock")
            .insert(host.to_string(), credential);
    }

    fn credential(&self, host: &str) -> Result<Credential, ArtifactError> {
        if let Some(found) = self.credentials.lock().expect("lock").get(host) {
            return Ok(found.clone());
        }
        let found = self.config.credential(host)?;
        self.credentials
            .lock()
            .expect("lock")
            .insert(host.to_string(), found.clone());
        Ok(found)
    }

    fn auth(&self, host: &str) -> Result<RegistryAuth, ArtifactError> {
        Ok(match self.credential(host)? {
            Credential::Anonymous => RegistryAuth::Anonymous,
            Credential::Basic { username, password } => RegistryAuth::Basic(username, password),
        })
    }

    /// The reference `oci-client` uses, with the credential stored for its host.
    async fn reference(
        &self,
        repository: &Repository,
        reference: &str,
    ) -> Result<(Reference, RegistryAuth), ArtifactError> {
        let auth = self.auth(&repository.host)?;
        let image = if reference.starts_with("sha256:") {
            Reference::with_digest(
                repository.host.clone(),
                repository.path.clone(),
                reference.to_string(),
            )
        } else {
            Reference::with_tag(
                repository.host.clone(),
                repository.path.clone(),
                reference.to_string(),
            )
        };
        self.client
            .store_auth_if_needed(image.resolve_registry(), &auth)
            .await;
        Ok((image, auth))
    }

    fn base_url(&self, host: &str) -> String {
        let scheme = if self.insecure.iter().any(|h| h == host) {
            "http"
        } else {
            "https"
        };
        // Docker Hub's API lives on registry-1.docker.io.
        let api = if host == "docker.io" {
            "registry-1.docker.io"
        } else {
            host
        };
        format!("{scheme}://{api}")
    }

    /// Sends a request built by `build`, answering an authentication challenge once with a
    /// token for `scopes` (or basic credentials).
    async fn send(
        &self,
        host: &str,
        scopes: &[String],
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ArtifactError> {
        self.send_on(&self.http, host, scopes, build).await
    }

    /// [`Self::send`] with `client`; what answered a challenge of `host` before is sent at once.
    async fn send_on(
        &self,
        client: &reqwest::Client,
        host: &str,
        scopes: &[String],
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ArtifactError> {
        let key = (host.to_string(), scopes.join(" "));
        let cached = self.tokens.lock().expect("lock").get(&key).cloned();
        let mut request = build(client);
        match &cached {
            Some(Granted::Bearer(token)) => request = request.bearer_auth(token),
            Some(Granted::Basic) => {
                if let Credential::Basic { username, password } = self.credential(host)? {
                    request = request.basic_auth(username, Some(password));
                }
            }
            None => {}
        }
        let response = request.send().await.map_err(|e| network(host, &e))?;
        if response.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let challenge = response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .map(Challenge::parse)
            .ok_or_else(|| ArtifactError::Denied {
                host: host.to_string(),
                detail: "unauthorized, without an authentication challenge".into(),
            })?;
        let credential = self.credential(host)?;
        let request = match challenge {
            Challenge::Basic => match &credential {
                Credential::Basic { username, password } => {
                    self.tokens
                        .lock()
                        .expect("lock")
                        .insert(key, Granted::Basic);
                    build(client).basic_auth(username, Some(password))
                }
                Credential::Anonymous => {
                    return Err(ArtifactError::Denied {
                        host: host.to_string(),
                        detail: "the registry wants credentials and none are configured".into(),
                    });
                }
            },
            Challenge::Bearer { realm, service } => {
                let token = self
                    .token(host, &realm, service.as_deref(), scopes, &credential)
                    .await?;
                self.tokens
                    .lock()
                    .expect("lock")
                    .insert(key, Granted::Bearer(token.clone()));
                build(client).bearer_auth(token)
            }
        };
        request.send().await.map_err(|e| network(host, &e))
    }

    /// \[ADR 0196\] The answer to a GET of the blob `digest`, bytes `from..to` of it when `range`
    /// says, once it is a success (200 or 206), its body unread. A registry's redirect is followed
    /// ([`Self::ask_blob`]); when it leads to a host this machine can't connect to, the blob is
    /// asked of the registry again with [`LAYER_STREAM`], and so is every blob of that registry
    /// after it ([`Self::detour`]).
    async fn blob(
        &self,
        repository: &Repository,
        digest: &Digest,
        range: Option<(u64, u64)>,
    ) -> Result<reqwest::Response, ArtifactError> {
        let detoured = self
            .detours
            .lock()
            .expect("lock")
            .contains_key(&repository.host);
        if !detoured {
            match self.ask_blob(repository, digest, range, false).await? {
                Asked::Answered(response) => return Ok(response),
                Asked::Unreachable { host, error } => {
                    tracing::debug!("{error}: asking {} to send it itself", repository.host);
                    self.detour(&repository.host, &host);
                }
            }
        }
        match self.ask_blob(repository, digest, range, true).await? {
            Asked::Answered(response) => Ok(response),
            // A registry that redirects all the same: that failure is the download's.
            Asked::Unreachable { error, .. } => Err(error),
        }
    }

    /// \[ADR 0196\] Records that `registry`'s redirects lead to `unreachable`, which this machine
    /// can't connect to, and says so once: only the request that records it tells.
    fn detour(&self, registry: &str, unreachable: &str) {
        let first = match self
            .detours
            .lock()
            .expect("lock")
            .entry(registry.to_string())
        {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(unreachable.to_string());
                true
            }
            std::collections::btree_map::Entry::Occupied(_) => false,
        };
        if first {
            (self.tell)(&format!(
                "can't reach {unreachable}, where {registry} sends downloads: pulling through {registry} instead (allow {unreachable} for a faster pull)"
            ));
        }
    }

    /// \[ADR 0196\] One GET of the blob `digest` (bytes `from..to` when `range` says), with
    /// [`LAYER_STREAM`] when `stream`, following each redirect: to the registry's own origin with
    /// its credential, to any other without it, `Range` with each. A failure to connect to
    /// another host (resolving its name, its port, TLS), or an answer the network between gave
    /// for it (`hushrun_core::blocks::refused_by_network`, ADR 0202), is [`Asked::Unreachable`];
    /// any other
    /// failure, or an answer that isn't a success, is an error.
    async fn ask_blob(
        &self,
        repository: &Repository,
        digest: &Digest,
        range: Option<(u64, u64)>,
        stream: bool,
    ) -> Result<Asked, ArtifactError> {
        let host = repository.host.as_str();
        let what = repository.at_digest(digest);
        let url = format!(
            "{}/v2/{}/blobs/{digest}",
            self.base_url(host),
            repository.path
        );
        let origin = reqwest::Url::parse(&url)
            .map_err(|e| ArtifactError::Invalid(format!("{what}: {url}: {e}")))?;
        let scopes = [format!("repository:{}:pull", repository.path)];
        let get = |http: &reqwest::Client, url: &reqwest::Url, registry: bool| {
            let mut request = http.get(url.clone());
            if let Some((from, to)) = range {
                request = request.header(
                    reqwest::header::RANGE,
                    format!("bytes={from}-{}", to.saturating_sub(1)),
                );
            }
            if stream && registry {
                request = request.header(LAYER_STREAM, "1");
            }
            request
        };
        let mut at = origin.clone();
        let mut response = self
            .send_on(&self.blobs, host, &scopes, |http| get(http, &at, true))
            .await?;
        let mut hops = 0;
        while response.status().is_redirection() {
            hops += 1;
            if hops > REDIRECTS_MOST {
                return Err(ArtifactError::Network(format!(
                    "{host}: {what}: more than {REDIRECTS_MOST} redirects"
                )));
            }
            let next = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|location| at.join(location).ok())
                .filter(|next| matches!(next.scheme(), "http" | "https"))
                .ok_or_else(|| {
                    ArtifactError::Network(format!(
                        "{}: {what}: HTTP {} without a location to follow",
                        authority(&at),
                        response.status()
                    ))
                })?;
            at = next;
            response = if same_origin(&at, &origin) {
                self.send_on(&self.blobs, host, &scopes, |http| get(http, &at, true))
                    .await?
            } else {
                // Another host: never the registry's credential.
                match get(&self.blobs, &at, false).send().await {
                    // \[ADR 0202\] The network between refused it with its own answer (a proxy's
                    // 403 page, not the store's XML error): out of reach, as a failed connection.
                    Ok(response)
                        if !response.status().is_success()
                            && !response.status().is_redirection() =>
                    {
                        let status = response.status();
                        let body = response.bytes().await.unwrap_or_default();
                        let head = &body[..body.len().min(4096)];
                        if hushrun_core::blocks::refused_by_network(status.as_u16(), head) {
                            let unreachable = authority(&at);
                            return Ok(Asked::Unreachable {
                                error: ArtifactError::Network(format!(
                                    "{unreachable}: {what}: HTTP {status} from the network, not the store"
                                )),
                                host: unreachable,
                            });
                        }
                        let said: String =
                            String::from_utf8_lossy(head).chars().take(300).collect();
                        return Err(ArtifactError::Network(format!(
                            "{}: {what}: HTTP {status}: {said}",
                            authority(&at)
                        )));
                    }
                    Ok(response) => response,
                    Err(e) if e.is_connect() => {
                        let unreachable = authority(&at);
                        return Ok(Asked::Unreachable {
                            error: network(&unreachable, &e),
                            host: unreachable,
                        });
                    }
                    Err(e) => return Err(network(&authority(&at), &e)),
                }
            };
        }
        let status = response.status();
        if status.is_success() {
            return Ok(Asked::Answered(response));
        }
        let registry = same_origin(&at, &origin);
        let from = authority(&at);
        let text = response.text().await.unwrap_or_default();
        let said: String = text.chars().take(300).collect();
        Err(match status.as_u16() {
            404 if registry => ArtifactError::NotFound(what),
            401 | 403 if registry => ArtifactError::Denied {
                host: host.to_string(),
                detail: format!("{what}: HTTP {status}"),
            },
            _ => ArtifactError::Network(format!("{from}: {what}: HTTP {status}: {said}")),
        })
    }

    /// \[K-14\] Uploads `stream` (the blob `digest`, `size` bytes) in requests of at most `chunk`
    /// bytes: POST `/blobs/uploads/`, a PATCH per chunk at the offset the upload has reached, then
    /// PUT `?digest=`. The bytes are hashed on the way: a blob that isn't its digest or its size
    /// is never closed, and the open upload expires on the registry.
    async fn push_chunked(
        &self,
        repository: &Repository,
        digest: &Digest,
        size: u64,
        mut stream: BlobStream,
        chunk: usize,
    ) -> Result<(), ArtifactError> {
        let host = repository.host.as_str();
        let what = repository.at_digest(digest);
        let base = self.base_url(host);
        let scopes = [format!("repository:{}:pull,push", repository.path)];
        let start = format!("{base}/v2/{}/blobs/uploads/", repository.path);
        let response = self
            .send(host, &scopes, |http| {
                http.post(&start).header("content-length", "0")
            })
            .await?;
        let mut location = match response.status().as_u16() {
            202 => upload_location(&base, &response, &what)?,
            status => {
                return Err(
                    upload_refused(host, &what, "opening its upload", status, response).await,
                );
            }
        };
        let mut hasher = Sha256::new();
        let mut offset = 0u64;
        let mut buffer = bytes::BytesMut::new();
        let mut ended = false;
        while !ended {
            match stream.next().await {
                Some(Ok(bytes)) => buffer.extend_from_slice(&bytes),
                Some(Err(e)) => {
                    return Err(ArtifactError::Invalid(format!("reading {what}: {e}")));
                }
                None => ended = true,
            }
            while buffer.len() >= chunk || (ended && !buffer.is_empty()) {
                let piece = buffer.split_to(chunk.min(buffer.len())).freeze();
                hasher.update(&piece);
                let end = offset + piece.len() as u64 - 1;
                let at = location.clone();
                let response = self
                    .send(host, &scopes, |http| {
                        http.patch(&at)
                            .header("content-type", "application/octet-stream")
                            .header("content-range", format!("{offset}-{end}"))
                            .body(piece.clone())
                    })
                    .await?;
                match response.status().as_u16() {
                    202 => location = upload_location(&base, &response, &what)?,
                    status => {
                        return Err(upload_refused(
                            host,
                            &what,
                            &format!("uploading bytes {offset}-{end}"),
                            status,
                            response,
                        )
                        .await);
                    }
                }
                offset = end + 1;
            }
        }
        let actual = Digest::from_bytes(hasher.finalize().into());
        if actual != *digest || offset != size {
            return Err(ArtifactError::DigestMismatch {
                what: format!("blob {digest} ({offset} of {size} bytes)"),
                expected: digest.to_string(),
                actual: actual.to_string(),
            });
        }
        let close = format!(
            "{location}{}digest={digest}",
            if location.contains('?') { '&' } else { '?' }
        );
        let response = self
            .send(host, &scopes, |http| {
                http.put(&close).header("content-length", "0")
            })
            .await?;
        match response.status().as_u16() {
            201 => Ok(()),
            status => {
                Err(upload_refused(host, &what, "closing its upload", status, response).await)
            }
        }
    }

    async fn token(
        &self,
        host: &str,
        realm: &str,
        service: Option<&str>,
        scopes: &[String],
        credential: &Credential,
    ) -> Result<String, ArtifactError> {
        let mut query: Vec<(&str, &str)> = scopes.iter().map(|s| ("scope", s.as_str())).collect();
        if let Some(service) = service {
            query.push(("service", service));
        }
        let mut request = self.http.get(realm).query(&query);
        if let Credential::Basic { username, password } = credential {
            request = request.basic_auth(username, Some(password));
        }
        let response = request.send().await.map_err(|e| network(host, &e))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ArtifactError::Denied {
                host: host.to_string(),
                detail: format!(
                    "the token service refused {} (HTTP {status})",
                    scopes.join(", ")
                ),
            });
        }
        #[derive(serde::Deserialize)]
        struct TokenResponse {
            #[serde(default)]
            token: Option<String>,
            #[serde(default)]
            access_token: Option<String>,
        }
        let body: TokenResponse = response.json().await.map_err(|e| {
            ArtifactError::Network(format!(
                "{host}: unexpected token response: {}",
                e.without_url()
            ))
        })?;
        body.token.or(body.access_token).ok_or_else(|| {
            ArtifactError::Network(format!("{host}: the token response has no token"))
        })
    }
}

/// A `WWW-Authenticate` challenge.
#[derive(Debug, PartialEq, Eq)]
enum Challenge {
    Basic,
    Bearer {
        realm: String,
        service: Option<String>,
    },
}

impl Challenge {
    fn parse(header: &str) -> Challenge {
        let (scheme, params) = header.split_once(' ').unwrap_or((header, ""));
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Challenge::Basic;
        }
        let mut realm = String::new();
        let mut service = None;
        // key="value" pairs separated by commas; values may contain commas inside quotes.
        let mut rest = params.trim();
        while let Some((key, after)) = rest.split_once('=') {
            let key = key.trim().trim_start_matches(',').trim();
            let after = after.trim_start();
            let (value, next) = if let Some(quoted) = after.strip_prefix('"') {
                match quoted.split_once('"') {
                    Some((value, next)) => (value, next),
                    None => (quoted, ""),
                }
            } else {
                after.split_once(',').unwrap_or((after, ""))
            };
            match key {
                "realm" => realm = value.to_string(),
                "service" => service = Some(value.to_string()),
                _ => {}
            }
            rest = next.trim_start().trim_start_matches(',');
        }
        Challenge::Bearer { realm, service }
    }
}

/// \[K-14\] Where an upload goes on: the answer's `Location`, made absolute against `base`.
fn upload_location(
    base: &str,
    response: &reqwest::Response,
    what: &str,
) -> Result<String, ArtifactError> {
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            ArtifactError::Network(format!("{what}: the registry named no upload location"))
        })?;
    Ok(
        if location.starts_with("http://") || location.starts_with("https://") {
            location.to_string()
        } else {
            format!("{base}/{}", location.trim_start_matches('/'))
        },
    )
}

/// \[K-14\] The error an upload's request that wasn't taken becomes: the registry's own words,
/// the first 300 characters of them.
async fn upload_refused(
    host: &str,
    what: &str,
    doing: &str,
    status: u16,
    response: reqwest::Response,
) -> ArtifactError {
    let text = response.text().await.unwrap_or_default();
    let said: String = text.chars().take(300).collect();
    match status {
        401 | 403 => ArtifactError::Denied {
            host: host.to_string(),
            detail: format!("{what}: {doing}: HTTP {status} {said}"),
        },
        _ => ArtifactError::Network(format!("{host}: {what}: {doing}: HTTP {status}: {said}")),
    }
}

/// \[ADR 0196\] How a blob's GET ended, short of an error.
enum Asked {
    /// A success, from the registry or where it sent the request; the body unread.
    Answered(reqwest::Response),
    /// The registry sent the request to `host`, another host, which couldn't be connected to.
    Unreachable { host: String, error: ArtifactError },
}

/// `host`, or `host:port` when the port isn't the scheme's own.
fn authority(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Whether `a` and `b` are one origin (scheme, host and port): a credential goes nowhere else.
fn same_origin(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

fn network(host: &str, err: &reqwest::Error) -> ArtifactError {
    ArtifactError::Network(format!("{host}: {}", strip_url(err)))
}

fn strip_url(err: &reqwest::Error) -> String {
    let mut text = err.to_string();
    if let Some(url) = err.url() {
        text = text.replace(url.as_str(), "");
    }
    text
}

/// Maps an `oci-client` error; messages carry hosts and statuses, never credentials.
fn map(host: &str, what: &str, err: OciDistributionError) -> ArtifactError {
    use OciDistributionError as E;
    match err {
        E::AuthenticationFailure(detail) => ArtifactError::Denied {
            host: host.to_string(),
            detail,
        },
        E::UnauthorizedError { .. } => ArtifactError::Denied {
            host: host.to_string(),
            detail: format!("{what}: not authorized"),
        },
        E::ImageManifestNotFoundError(_) => ArtifactError::NotFound(what.to_string()),
        E::ServerError { code: 404, .. } => ArtifactError::NotFound(what.to_string()),
        E::ServerError {
            code: 401 | 403,
            message,
            ..
        } => ArtifactError::Denied {
            host: host.to_string(),
            detail: format!("{what}: {message}"),
        },
        E::RegistryError { envelope, .. }
            if envelope.errors.iter().any(|e| {
                matches!(
                    e.code,
                    oci_client::errors::OciErrorCode::Denied
                        | oci_client::errors::OciErrorCode::Unauthorized
                )
            }) =>
        {
            ArtifactError::Denied {
                host: host.to_string(),
                detail: format!("{what}: denied"),
            }
        }
        E::RegistryError { envelope, .. }
            if envelope.errors.iter().any(|e| {
                matches!(
                    e.code,
                    oci_client::errors::OciErrorCode::ManifestUnknown
                        | oci_client::errors::OciErrorCode::BlobUnknown
                        | oci_client::errors::OciErrorCode::NameUnknown
                )
            }) =>
        {
            ArtifactError::NotFound(what.to_string())
        }
        E::UnsupportedMediaTypeError(media_type) => ArtifactError::Unsupported(media_type),
        E::RequestError(e) => ArtifactError::Network(format!("{host}: {what}: {}", strip_url(&e))),
        other => ArtifactError::Network(format!("{host}: {what}: {other}")),
    }
}

#[async_trait]
impl Registry for OciRegistry {
    async fn manifest(
        &self,
        repository: &Repository,
        reference: &str,
    ) -> Result<Manifest, ArtifactError> {
        let (image, auth) = self.reference(repository, reference).await?;
        let what = format!("{repository}:{reference}");
        let (bytes, _) = self
            .client
            .pull_manifest_raw(&image, &auth, &MANIFEST_TYPES)
            .await
            .map_err(|e| map(&repository.host, &what, e))?;
        let media_type = media_type_of(&bytes)
            .ok_or_else(|| ArtifactError::Unsupported(format!("{what}: no mediaType")))?;
        Ok(Manifest {
            media_type,
            bytes: bytes.to_vec(),
        })
    }

    async fn head(
        &self,
        repository: &Repository,
        reference: &str,
    ) -> Result<Option<Digest>, ArtifactError> {
        let (image, auth) = self.reference(repository, reference).await?;
        let what = format!("{repository}:{reference}");
        match self.client.fetch_manifest_digest(&image, &auth).await {
            Ok(digest) => Digest::parse(&digest)
                .map(Some)
                .map_err(|_| ArtifactError::Unsupported(format!("{what}: digest {digest}"))),
            Err(e) => match map(&repository.host, &what, e) {
                ArtifactError::NotFound(_) => Ok(None),
                other => Err(other),
            },
        }
    }

    async fn blob_exists(
        &self,
        repository: &Repository,
        digest: &Digest,
    ) -> Result<bool, ArtifactError> {
        let (image, _) = self.reference(repository, "latest").await?;
        self.client
            .blob_exists(&image, &digest.to_string())
            .await
            .map_err(|e| map(&repository.host, &repository.at_digest(digest), e))
    }

    async fn mount(
        &self,
        from: &Repository,
        to: &Repository,
        digest: &Digest,
    ) -> Result<Mount, ArtifactError> {
        let url = format!(
            "{}/v2/{}/blobs/uploads/?mount={digest}&from={}",
            self.base_url(&to.host),
            to.path,
            from.path
        );
        // The token must cover pulling from the source as well (A-2).
        let scopes = [
            format!("repository:{}:pull,push", to.path),
            format!("repository:{}:pull", from.path),
        ];
        let response = self
            .send(&to.host, &scopes, |http| {
                http.post(&url).header("content-length", "0")
            })
            .await?;
        match response.status().as_u16() {
            201 => Ok(Mount::Mounted),
            // Declined: an upload session was opened instead; it expires unused.
            202 => Ok(Mount::Declined),
            401 | 403 => Err(ArtifactError::Denied {
                host: to.host.clone(),
                detail: format!("mounting {digest} from {from} into {to}"),
            }),
            // Some registries refuse mounts they don't support; uploading still works.
            404 | 405 | 501 => Ok(Mount::Declined),
            status => Err(ArtifactError::Network(format!(
                "{}: mounting {digest} into {to}: HTTP {status}",
                to.host
            ))),
        }
    }

    async fn copy_blob(
        &self,
        from: &Repository,
        to: &Repository,
        blob: &Descriptor,
    ) -> Result<(), ArtifactError> {
        let (source, _) = self.reference(from, "latest").await?;
        let (destination, _) = self.reference(to, "latest").await?;
        let descriptor = OciDescriptor {
            media_type: blob.media_type.clone(),
            digest: blob.digest.to_string(),
            size: i64::try_from(blob.size).unwrap_or(i64::MAX),
            urls: None,
            annotations: None,
            ..OciDescriptor::default()
        };
        let what = from.at_digest(&blob.digest);
        let pulled = self
            .client
            .pull_blob_stream(&source, &descriptor)
            .await
            .map_err(|e| map(&from.host, &what, e))?;
        let verdict = Arc::new(Mutex::new(None));
        let stream = verified(pulled.stream, blob.digest, blob.size, verdict.clone());
        let pushed = self
            .client
            .push_blob_stream(
                &destination,
                stream,
                &blob.digest.to_string(),
                Some(blob.size),
            )
            .await;
        if let Some(mismatch) = verdict.lock().expect("lock").take() {
            return Err(mismatch);
        }
        pushed
            .map(|_| ())
            .map_err(|e| map(&to.host, &to.at_digest(&blob.digest), e))
    }

    async fn push_blob(
        &self,
        repository: &Repository,
        digest: &Digest,
        size: u64,
        stream: BlobStream,
    ) -> Result<(), ArtifactError> {
        if let Some(chunk) = self.chunk_bytes {
            return self
                .push_chunked(repository, digest, size, stream, chunk)
                .await;
        }
        let (destination, _) = self.reference(repository, "latest").await?;
        let verdict = Arc::new(Mutex::new(None));
        let stream = verified(stream, *digest, size, verdict.clone());
        let pushed = self
            .client
            .push_blob_stream(&destination, stream, &digest.to_string(), Some(size))
            .await;
        if let Some(mismatch) = verdict.lock().expect("lock").take() {
            return Err(mismatch);
        }
        pushed
            .map(|_| ())
            .map_err(|e| map(&repository.host, &repository.at_digest(digest), e))
    }

    async fn pull_blob(
        &self,
        repository: &Repository,
        digest: &Digest,
        most: u64,
    ) -> Result<Vec<u8>, ArtifactError> {
        let mut bytes = Vec::new();
        self.pull_blob_to(repository, digest, most, &mut bytes)
            .await?;
        Ok(bytes)
    }

    async fn pull_blob_to(
        &self,
        repository: &Repository,
        digest: &Digest,
        most: u64,
        out: &mut (dyn std::io::Write + Send),
    ) -> Result<u64, ArtifactError> {
        let what = repository.at_digest(digest);
        let mut stream = self.blob(repository, digest, None).await?.bytes_stream();
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| ArtifactError::Network(format!("{what}: {e}")))?;
            written += chunk.len() as u64;
            if written > most {
                return Err(ArtifactError::Invalid(format!(
                    "{what} is larger than {most} bytes"
                )));
            }
            hasher.update(&chunk);
            out.write_all(&chunk)
                .map_err(|e| ArtifactError::Invalid(format!("writing {what}: {e}")))?;
        }
        let actual = Digest::from_bytes(hasher.finalize().into());
        if actual != *digest {
            return Err(ArtifactError::DigestMismatch {
                what,
                expected: digest.to_string(),
                actual: actual.to_string(),
            });
        }
        Ok(written)
    }

    async fn pull_blob_range(
        &self,
        repository: &Repository,
        digest: &Digest,
        from: u64,
        to: u64,
        out: &mut (dyn for<'b> FnMut(&'b [u8]) -> Result<(), ArtifactError> + Send),
    ) -> Result<Ranged, ArtifactError> {
        let what = repository.at_digest(digest);
        let answer = self.blob(repository, digest, Some((from, to))).await?;
        // A 200 is the whole blob: dropped unread, so the connection closes.
        if answer.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Ok(Ranged::Whole);
        }
        let mut stream = answer.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| ArtifactError::Network(format!("{what}: {e}")))?;
            out(&chunk)?;
        }
        Ok(Ranged::Part)
    }

    async fn referrers(
        &self,
        repository: &Repository,
        digest: &Digest,
    ) -> Result<Option<Vec<u8>>, ArtifactError> {
        let url = format!(
            "{}/v2/{}/referrers/{digest}",
            self.base_url(&repository.host),
            repository.path
        );
        let scopes = [format!("repository:{}:pull", repository.path)];
        let response = self
            .send(&repository.host, &scopes, |http| {
                http.get(&url).header("accept", crate::registry::OCI_INDEX)
            })
            .await?;
        let status = response.status().as_u16();
        let index = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with(crate::registry::OCI_INDEX));
        match status {
            200 if index => Ok(Some(
                response
                    .bytes()
                    .await
                    .map_err(|e| network(&repository.host, &e))?
                    .to_vec(),
            )),
            // No such API: the distribution spec's 404 (registry:2), or a registry that knows no
            // such route (405). Referrers live under the tag schema's tag.
            404 | 405 => Ok(None),
            // Anything else (a refusal, a server's error, a page that isn't an index) is an
            // error, never "no API": writing the tag schema's index then could hide a referrer.
            _ => Err(ArtifactError::Invalid(format!(
                "{}: the referrers of {digest} answered {status}{}",
                repository.host,
                if status == 200 {
                    " with no image index"
                } else {
                    ""
                }
            ))),
        }
    }

    async fn check_access(&self, repository: &Repository) -> Result<(), ArtifactError> {
        let url = format!(
            "{}/v2/{}/tags/list?n=1",
            self.base_url(&repository.host),
            repository.path
        );
        let scopes = [format!("repository:{}:pull", repository.path)];
        let response = self
            .send(&repository.host, &scopes, |http| http.get(&url))
            .await?;
        match response.status().as_u16() {
            200 | 404 => Ok(()),
            401 | 403 => Err(ArtifactError::Denied {
                host: repository.host.clone(),
                detail: format!("reading {repository}"),
            }),
            status => Err(ArtifactError::Network(format!(
                "{}: listing {repository}: HTTP {status}",
                repository.host
            ))),
        }
    }

    async fn push_manifest(
        &self,
        repository: &Repository,
        reference: &str,
        manifest: &Manifest,
    ) -> Result<Option<Digest>, ArtifactError> {
        let url = format!(
            "{}/v2/{}/manifests/{reference}",
            self.base_url(&repository.host),
            repository.path
        );
        let scopes = [format!("repository:{}:pull,push", repository.path)];
        let body = Bytes::from(manifest.bytes.clone());
        let response = self
            .send(&repository.host, &scopes, |http| {
                http.put(&url)
                    .header("content-type", &manifest.media_type)
                    .body(body.clone())
            })
            .await?;
        let status = response.status();
        let what = format!("{repository}:{reference}");
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ArtifactError::Denied {
                host: repository.host.clone(),
                detail: format!("pushing {what}"),
            });
        }
        // K-14: a registry that keeps a tag where it is (hushrun's: a fixed tag naming another
        // image, the moving one held by a newer run) says why in its error's message.
        if status == reqwest::StatusCode::CONFLICT {
            let text = response.text().await.unwrap_or_default();
            return Err(ArtifactError::Conflict {
                what,
                message: registry_message(&text),
            });
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(ArtifactError::Network(format!(
                "{}: pushing {what}: HTTP {status}: {}",
                repository.host,
                text.chars().take(300).collect::<String>()
            )));
        }
        let reported = response
            .headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok())
            .map(|v| {
                Digest::parse(v).map_err(|_| ArtifactError::DigestMismatch {
                    what: format!("{what} (Docker-Content-Digest)"),
                    expected: manifest.digest().to_string(),
                    actual: v.to_string(),
                })
            })
            .transpose()?;
        Ok(reported)
    }
}

/// The first error's message of a registry's error body (`{"errors": [{"code", "message"}]}`),
/// else the body's first 300 characters.
fn registry_message(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v["errors"][0]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| text.chars().take(300).collect())
}

/// Passes `stream` through, hashing it; at the end, a size or digest mismatch becomes an error
/// item (so the upload never completes) and is recorded in `verdict`.
fn verified(
    stream: futures_util::stream::BoxStream<'static, Result<Bytes, std::io::Error>>,
    expected: Digest,
    size: u64,
    verdict: Arc<Mutex<Option<ArtifactError>>>,
) -> impl Stream<Item = oci_client::errors::Result<Bytes>> + Send + 'static {
    let state = Arc::new(Mutex::new((Sha256::new(), 0u64)));
    let hashing = {
        let state = state.clone();
        stream.map(move |item| {
            let chunk = item.map_err(OciDistributionError::IoError)?;
            let mut guard = state.lock().expect("lock");
            guard.0.update(&chunk);
            guard.1 += chunk.len() as u64;
            Ok(chunk)
        })
    };
    let end = futures_util::stream::once(async move {
        let (hasher, length) = std::mem::take(&mut *state.lock().expect("lock"));
        let actual = Digest::from_bytes(hasher.finalize().into());
        if actual == expected && length == size {
            None
        } else {
            let mismatch = ArtifactError::DigestMismatch {
                what: format!("blob {expected} ({length} of {size} bytes)"),
                expected: expected.to_string(),
                actual: actual.to_string(),
            };
            *verdict.lock().expect("lock") = Some(mismatch.clone());
            Some(Err(OciDistributionError::IoError(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                mismatch.to_string(),
            ))))
        }
    })
    .filter_map(|item| async move { item });
    hashing.chain(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_parse() {
        assert_eq!(
            Challenge::parse(
                r#"Bearer realm="https://auth.docker.io/token",service="registry.docker.io",scope="repository:a:pull,push""#
            ),
            Challenge::Bearer {
                realm: "https://auth.docker.io/token".into(),
                service: Some("registry.docker.io".into())
            }
        );
        assert_eq!(
            Challenge::parse(r#"Bearer realm="https://us-docker.pkg.dev/v2/token""#),
            Challenge::Bearer {
                realm: "https://us-docker.pkg.dev/v2/token".into(),
                service: None
            }
        );
        assert_eq!(
            Challenge::parse(r#"Basic realm="Registry""#),
            Challenge::Basic
        );
    }

    fn collect(
        digest: Digest,
        size: u64,
        chunks: Vec<&'static [u8]>,
    ) -> (Vec<Result<Bytes, String>>, Option<ArtifactError>) {
        let verdict = Arc::new(Mutex::new(None));
        let source =
            futures_util::stream::iter(chunks.into_iter().map(|c| Ok(Bytes::from_static(c))))
                .boxed();
        let items = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(
                verified(source, digest, size, verdict.clone())
                    .map(|r| r.map_err(|e| e.to_string()))
                    .collect::<Vec<_>>(),
            );
        let verdict = verdict.lock().unwrap().take();
        (items, verdict)
    }

    /// \[K-14\] A registry on the loopback that keeps blobs in memory, takes uploads as POST,
    /// PATCH and PUT, and answers 413 to any request whose body is larger than `most` bytes, as
    /// hushrun's does: every request's method and body size is logged.
    struct ChunkRegistry {
        server: hushrun_testkit::http::Server,
        log: Arc<Mutex<Vec<(String, usize)>>>,
        blobs: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    }

    impl ChunkRegistry {
        fn start(most: usize) -> ChunkRegistry {
            use hushrun_testkit::http::{Reply, Response, Server};
            let log = Arc::new(Mutex::new(Vec::new()));
            let blobs: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::default();
            let uploads: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::default();
            let (logged, held) = (log.clone(), blobs.clone());
            let server = Server::start(move |request| {
                logged
                    .lock()
                    .unwrap()
                    .push((request.method.clone(), request.body.len()));
                if request.body.len() > most {
                    return Reply::Send(Response::new(413));
                }
                let path = request.path.as_str();
                if path == "/v2/" {
                    return Reply::Send(Response::new(200));
                }
                if let Some((_, digest)) = path.split_once("/blobs/sha256:") {
                    let digest = format!("sha256:{digest}");
                    return Reply::Send(match held.lock().unwrap().get(&digest) {
                        Some(b) => Response::new(200)
                            .header("content-length", b.len().to_string())
                            .header("docker-content-digest", digest),
                        None => Response::new(404),
                    });
                }
                let Some((_, id)) = path.split_once("/blobs/uploads/") else {
                    return Reply::Send(Response::new(404));
                };
                let mut uploads = uploads.lock().unwrap();
                let at = |id: &str, len: usize| {
                    Response::new(202)
                        .header("location", format!("/v2/acme/shop/blobs/uploads/{id}"))
                        .header("range", format!("0-{}", len.saturating_sub(1)))
                };
                match request.method.as_str() {
                    "POST" => {
                        let id = format!("u{}", uploads.len());
                        if let Some(digest) = request.query("digest") {
                            held.lock()
                                .unwrap()
                                .insert(digest.into(), request.body.clone());
                            return Reply::Send(
                                Response::new(201)
                                    .header("location", format!("/v2/acme/shop/blobs/{digest}"))
                                    .header("docker-content-digest", digest),
                            );
                        }
                        uploads.insert(id.clone(), request.body.clone());
                        Reply::Send(at(&id, request.body.len()))
                    }
                    "PATCH" => {
                        let Some(bytes) = uploads.get_mut(id) else {
                            return Reply::Send(Response::new(404));
                        };
                        if let Some(range) = request.header("content-range") {
                            let start: usize = range.split('-').next().unwrap().parse().unwrap();
                            if start != bytes.len() {
                                return Reply::Send(Response::new(416));
                            }
                        }
                        bytes.extend_from_slice(&request.body);
                        let len = bytes.len();
                        Reply::Send(at(id, len))
                    }
                    "PUT" => {
                        let Some(mut bytes) = uploads.remove(id) else {
                            return Reply::Send(Response::new(404));
                        };
                        bytes.extend_from_slice(&request.body);
                        let digest = request.query("digest").unwrap().to_string();
                        if Digest::of(&bytes).to_string() != digest {
                            return Reply::Send(Response::new(400));
                        }
                        held.lock().unwrap().insert(digest.clone(), bytes);
                        Reply::Send(
                            Response::new(201)
                                .header("location", format!("/v2/acme/shop/blobs/{digest}"))
                                .header("docker-content-digest", digest),
                        )
                    }
                    _ => Reply::Send(Response::new(405)),
                }
            });
            ChunkRegistry { server, log, blobs }
        }

        fn registry(&self) -> OciRegistry {
            let host = self.server.addr().to_string();
            OciRegistry::new(DockerConfig::default(), vec![host]).unwrap()
        }

        fn repository(&self) -> Repository {
            Repository {
                host: self.server.addr().to_string(),
                path: "acme/shop".into(),
            }
        }
    }

    fn push(
        registry: &OciRegistry,
        repository: &Repository,
        bytes: Vec<u8>,
    ) -> Result<(), ArtifactError> {
        let digest = Digest::of(&bytes);
        let size = bytes.len() as u64;
        // A stream of pieces that don't line up with the chunks.
        let pieces: Vec<Result<Bytes, std::io::Error>> = bytes
            .chunks(3 << 20)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(registry.push_blob(
                repository,
                &digest,
                size,
                futures_util::stream::iter(pieces).boxed(),
            ))
    }

    // covers: K-14
    #[test]
    fn a_chunked_push_never_sends_more_than_a_chunk_and_others_push_whole() {
        const MOST: usize = 16 << 20;
        let fake = ChunkRegistry::start(MOST);
        let repository = fake.repository();
        // 40 MiB and a bit: three chunks of at most 16 MiB, each at the offset reached.
        let big: Vec<u8> = (0..(40 << 20) + 5).map(|i| (i % 251) as u8).collect();
        let digest = Digest::of(&big).to_string();
        push(
            &fake.registry().chunked(MOST as u64),
            &repository,
            big.clone(),
        )
        .unwrap();
        assert_eq!(fake.blobs.lock().unwrap().get(&digest), Some(&big));
        let log = std::mem::take(&mut *fake.log.lock().unwrap());
        let patches: Vec<usize> = log
            .iter()
            .filter(|(m, _)| m == "PATCH")
            .map(|(_, n)| *n)
            .collect();
        assert_eq!(patches, [MOST, MOST, (8 << 20) + 5], "{log:?}");
        assert!(log.iter().all(|(_, n)| *n <= MOST), "{log:?}");
        // Bytes that aren't the digest are never closed: no PUT.
        let other = vec![7u8; 100];
        let refused = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(fake.registry().chunked(64).push_blob(
                &repository,
                &Digest::of(b"something else"),
                100,
                futures_util::stream::iter([Ok(Bytes::from(other))]).boxed(),
            ));
        assert!(
            matches!(refused, Err(ArtifactError::DigestMismatch { .. })),
            "{refused:?}"
        );
        let log = std::mem::take(&mut *fake.log.lock().unwrap());
        assert!(!log.iter().any(|(m, _)| m == "PUT"), "{log:?}");
        // Any other registry: one request carries the whole blob, as before.
        let small = vec![1u8; 4096];
        push(&fake.registry(), &repository, small.clone()).unwrap();
        let log = std::mem::take(&mut *fake.log.lock().unwrap());
        assert!(!log.iter().any(|(m, _)| m == "PATCH"), "{log:?}");
        assert!(log.iter().any(|(_, n)| *n == small.len()), "{log:?}");
        assert!(
            fake.blobs
                .lock()
                .unwrap()
                .contains_key(&Digest::of(&small).to_string())
        );
    }

    /// One request a fake server of [`Redirecting`] got for a blob.
    #[derive(Debug, Clone)]
    struct Asked {
        /// The blob's digest, from the path.
        digest: String,
        range: Option<String>,
        authorization: Option<String>,
        /// It carried `Hushrun-Layer-Stream: 1`.
        streamed: bool,
    }

    impl Asked {
        fn of(request: &hushrun_testkit::http::Request) -> Asked {
            Asked {
                digest: request
                    .path
                    .rsplit_once('/')
                    .map(|(_, d)| d.to_string())
                    .unwrap_or_default(),
                range: request.header("range").map(str::to_string),
                authorization: request.header("authorization").map(str::to_string),
                streamed: request.header(LAYER_STREAM) == Some("1"),
            }
        }
    }

    /// What the registry of [`Redirecting`] does with a blob's GET without the stream header.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Blobs {
        /// 307 to the store.
        Redirect,
        /// 500, the registry's own failure.
        Fail,
    }

    /// Where [`Redirecting`]'s redirects lead.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Store {
        /// A store that serves the blobs.
        Serves,
        /// A port nothing listens on.
        Closed,
        /// \[ADR 0202\] A host a sandbox's egress proxy refuses with its own 403 page.
        ProxyRefuses,
    }

    /// The bytes `range` (`bytes=a-b`) names of `blob` as a 206, or the whole as a 200.
    fn served(blob: &[u8], range: Option<&str>) -> hushrun_testkit::http::Response {
        use hushrun_testkit::http::Response;
        let Some((a, b)) = range
            .and_then(|r| r.strip_prefix("bytes="))
            .and_then(|r| r.split_once('-'))
        else {
            return Response::bytes(200, blob);
        };
        let from: usize = a.parse().unwrap();
        let to: usize = if b.is_empty() {
            blob.len()
        } else {
            b.parse::<usize>().unwrap() + 1
        };
        Response::bytes(206, &blob[from..to]).header(
            "content-range",
            format!("bytes {from}-{}/{}", to - 1, blob.len()),
        )
    }

    /// \[ADR 0196\] A registry on the loopback that takes only `hushrun:secret` and answers a
    /// blob's GET with a 307 to an object store on another port (as hushrun's sends a large layer
    /// to storage), unless the GET carries `Hushrun-Layer-Stream: 1`, when it sends the bytes
    /// itself. The store is a second server, or a port nothing listens on. Each server keeps the
    /// blob GETs it got.
    struct Redirecting {
        registry: hushrun_testkit::http::Server,
        /// `host:port` of the store.
        store: String,
        _store: Option<hushrun_testkit::http::Server>,
        at_registry: Arc<Mutex<Vec<Asked>>>,
        at_store: Arc<Mutex<Vec<Asked>>>,
        told: Arc<Mutex<Vec<String>>>,
    }

    impl Redirecting {
        /// `blobs` by digest, behind `store`.
        fn start(blobs: &[&[u8]], store: Store, answer: Blobs) -> Redirecting {
            use hushrun_testkit::http::{Reply, Response, Server};
            let held: Arc<BTreeMap<String, Vec<u8>>> = Arc::new(
                blobs
                    .iter()
                    .map(|b| (Digest::of(b).to_string(), b.to_vec()))
                    .collect(),
            );
            let at_store: Arc<Mutex<Vec<Asked>>> = Arc::default();
            let (stored, log) = (held.clone(), at_store.clone());
            let (store_addr, store_server) = if store != Store::Closed {
                let server = Server::start(move |request| {
                    let asked = Asked::of(&request);
                    log.lock().unwrap().push(asked.clone());
                    if store == Store::ProxyRefuses {
                        return Reply::Send(
                            Response::bytes(403, "Host not in allowlist\n")
                                .header("content-type", "text/plain"),
                        );
                    }
                    Reply::Send(match stored.get(&asked.digest) {
                        Some(blob) => served(blob, asked.range.as_deref()),
                        None => Response::new(404),
                    })
                });
                (server.addr().to_string(), Some(server))
            } else {
                let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                (closed.local_addr().unwrap().to_string(), None)
            };
            let at_registry: Arc<Mutex<Vec<Asked>>> = Arc::default();
            let (log, store) = (at_registry.clone(), store_addr.clone());
            let expected = format!(
                "Basic {}",
                base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    "hushrun:secret"
                )
            );
            let registry = Server::start(move |request| {
                if request.header("authorization") != Some(expected.as_str()) {
                    return Reply::Send(
                        Response::new(401).header("www-authenticate", "Basic realm=\"test\""),
                    );
                }
                if request.path == "/v2/" {
                    return Reply::Send(Response::new(200));
                }
                if !request.path.contains("/blobs/sha256:") {
                    return Reply::Send(Response::new(404));
                }
                let asked = Asked::of(&request);
                log.lock().unwrap().push(asked.clone());
                if asked.streamed {
                    return Reply::Send(match held.get(&asked.digest) {
                        Some(blob) => served(blob, asked.range.as_deref()),
                        None => Response::new(404),
                    });
                }
                Reply::Send(match answer {
                    Blobs::Redirect => Response::new(307).header(
                        "location",
                        format!("http://{store}/bucket/{}?X-Amz-Signature=abc", asked.digest),
                    ),
                    Blobs::Fail => Response::new(500),
                })
            });
            Redirecting {
                registry,
                store: store_addr,
                _store: store_server,
                at_registry,
                at_store,
                told: Arc::default(),
            }
        }

        fn repository(&self) -> Repository {
            Repository {
                host: self.registry.addr().to_string(),
                path: "acme/shop".into(),
            }
        }

        fn artifacts(&self) -> crate::Artifacts {
            let host = self.registry.addr().to_string();
            let told = self.told.clone();
            let registry = OciRegistry::new(DockerConfig::default(), vec![host.clone()])
                .unwrap()
                .telling(move |line| told.lock().unwrap().push(line.to_string()));
            registry.give(
                &host,
                Credential::Basic {
                    username: "hushrun".into(),
                    password: "secret".into(),
                },
            );
            crate::Artifacts::with_registry(Arc::new(registry)).unwrap()
        }

        /// Pulls each of `blobs`, one after the other as a pull does, with one client.
        fn pull(&self, blobs: &[&[u8]]) -> Vec<Result<Vec<u8>, ArtifactError>> {
            let artifacts = self.artifacts();
            let dir = tempfile::tempdir().unwrap();
            blobs
                .iter()
                .enumerate()
                .map(|(i, blob)| {
                    let path = dir.path().join(i.to_string());
                    artifacts
                        .pull_layer(
                            &self.repository(),
                            &Digest::of(blob),
                            Some(blob.len() as u64),
                            1 << 30,
                            &path,
                        )
                        .map(|()| std::fs::read(&path).unwrap())
                })
                .collect()
        }

        fn at_registry(&self) -> Vec<Asked> {
            self.at_registry.lock().unwrap().clone()
        }

        fn at_store(&self) -> Vec<Asked> {
            self.at_store.lock().unwrap().clone()
        }

        fn told(&self) -> Vec<String> {
            self.told.lock().unwrap().clone()
        }
    }

    /// 40 MiB and a bit, which comes down in ranges, and 4 KiB, which comes in one request.
    fn large_and_small() -> (Vec<u8>, Vec<u8>) {
        let large = (0..(40usize << 20) + 5).map(|i| (i % 251) as u8).collect();
        (large, vec![7u8; 4096])
    }

    // covers: B-240
    #[test]
    fn a_layer_redirected_to_storage_comes_from_there_without_the_registrys_credential() {
        let (large, small) = large_and_small();
        let fake = Redirecting::start(&[&large, &small], Store::Serves, Blobs::Redirect);
        let pulled = fake.pull(&[&large, &small]);
        assert_eq!(pulled[0].as_ref().unwrap(), &large);
        assert_eq!(pulled[1].as_ref().unwrap(), &small);
        let store = fake.at_store();
        let large_digest = Digest::of(&large).to_string();
        let ranges: Vec<&Asked> = store.iter().filter(|a| a.digest == large_digest).collect();
        // The large layer's ranges, each asked of the store with its Range.
        assert!(ranges.len() >= 2, "{store:?}");
        assert!(ranges.iter().all(|a| a.range.is_some()), "{store:?}");
        // The small one, whole, from the store too.
        let small_digest = Digest::of(&small).to_string();
        assert!(
            store
                .iter()
                .any(|a| a.digest == small_digest && a.range.is_none()),
            "{store:?}"
        );
        // The registry's credential never went to the store.
        assert!(store.iter().all(|a| a.authorization.is_none()), "{store:?}");
        // Redirects that work are followed: no stream asked of the registry, nothing told.
        let registry = fake.at_registry();
        assert!(registry.iter().all(|a| !a.streamed), "{registry:?}");
        assert!(fake.told().is_empty(), "{:?}", fake.told());
    }

    // covers: B-240
    #[test]
    fn a_redirect_this_machine_cant_reach_comes_through_the_registry_and_is_remembered() {
        let (large, small) = large_and_small();
        let fake = Redirecting::start(&[&large, &small], Store::Closed, Blobs::Redirect);
        let pulled = fake.pull(&[&large, &small]);
        assert_eq!(pulled[0].as_ref().unwrap(), &large);
        assert_eq!(pulled[1].as_ref().unwrap(), &small);
        // One line, naming the host that couldn't be reached and the registry the pull went
        // through instead.
        let told = fake.told();
        assert_eq!(told.len(), 1, "{told:?}");
        let registry_host = fake.registry.addr().to_string();
        assert!(told[0].contains(&fake.store), "{told:?}");
        assert!(told[0].contains(&registry_host), "{told:?}");
        let asked = fake.at_registry();
        let large_digest = Digest::of(&large).to_string();
        let large_asked: Vec<&Asked> = asked.iter().filter(|a| a.digest == large_digest).collect();
        // The large layer: redirected first, then each of its ranges asked again of the registry
        // with the header, Range kept.
        assert!(!large_asked[0].streamed, "{asked:?}");
        let streamed: Vec<&&Asked> = large_asked.iter().filter(|a| a.streamed).collect();
        assert!(streamed.len() >= 2, "{asked:?}");
        assert!(streamed.iter().all(|a| a.range.is_some()), "{asked:?}");
        // The next layer asks with the header right away.
        let small_digest = Digest::of(&small).to_string();
        let small_asked: Vec<&Asked> = asked.iter().filter(|a| a.digest == small_digest).collect();
        assert!(!small_asked.is_empty(), "{asked:?}");
        assert!(small_asked.iter().all(|a| a.streamed), "{asked:?}");
    }

    // covers: B-240
    #[test]
    fn a_proxys_refusal_of_the_storage_host_comes_through_the_registry_too() {
        // ADR 0202: an egress proxy that answers a host it doesn't allow with its own 403 (not
        // the store's XML error) is the network's refusal, as a connection that fails.
        let (_, small) = large_and_small();
        let fake = Redirecting::start(&[&small], Store::ProxyRefuses, Blobs::Redirect);
        let pulled = fake.pull(&[&small, &small]);
        assert_eq!(pulled[0].as_ref().unwrap(), &small);
        assert_eq!(pulled[1].as_ref().unwrap(), &small);
        assert_eq!(fake.told().len(), 1, "{:?}", fake.told());
        // The store was asked once; the second pull went to the registry at once.
        assert_eq!(fake.at_store().len(), 1);
    }

    // covers: B-240
    #[test]
    fn a_registry_that_fails_isnt_asked_to_stream_instead() {
        let (_, small) = large_and_small();
        let fake = Redirecting::start(&[&small], Store::Serves, Blobs::Fail);
        let pulled = fake.pull(&[&small]);
        let error = pulled[0].as_ref().unwrap_err();
        assert!(error.to_string().contains("500"), "{error}");
        let asked = fake.at_registry();
        assert!(!asked.is_empty(), "{asked:?}");
        assert!(asked.iter().all(|a| !a.streamed), "{asked:?}");
        assert!(fake.told().is_empty(), "{:?}", fake.told());
        // A store that answers, with an error of its own, is no unreachable host either.
        let fake = Redirecting::start(&[&small], Store::Serves, Blobs::Redirect);
        fake.at_store.lock().unwrap().clear();
        let artifacts = fake.artifacts();
        let dir = tempfile::tempdir().unwrap();
        let other = vec![1u8; 10];
        // A digest the store doesn't hold: the registry redirects, and the store answers 404.
        let missing = artifacts.pull_layer(
            &fake.repository(),
            &Digest::of(&other),
            Some(10),
            1 << 30,
            &dir.path().join("x"),
        );
        assert!(missing.is_err());
        assert!(fake.at_registry().iter().all(|a| !a.streamed));
        assert!(fake.told().is_empty(), "{:?}", fake.told());
    }

    // covers: A-2
    #[test]
    fn streamed_blobs_are_verified_while_copying() {
        let digest = Digest::of(b"hello world");
        let (items, verdict) = collect(digest, 11, vec![b"hello ", b"world"]);
        assert!(items.iter().all(Result::is_ok) && items.len() == 2);
        assert!(verdict.is_none());
        // Other bytes, or fewer of them, end the stream with an error.
        let (items, verdict) = collect(digest, 11, vec![b"hello ", b"there"]);
        assert!(items.last().unwrap().is_err());
        assert!(matches!(
            verdict,
            Some(ArtifactError::DigestMismatch { .. })
        ));
        let (items, _) = collect(digest, 11, vec![b"hello"]);
        assert!(items.last().unwrap().is_err());
    }
}
