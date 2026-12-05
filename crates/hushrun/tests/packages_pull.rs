//! `hushrun packages bake --oci-dir` and `hushrun packages pull` (K-14, K-15, ADR 0163): a store
//! baked and signed on one machine, published as an image, served by a registry that holds what
//! was published, and pulled into a fresh sandbox's folder, checked and trusted as K-7 says; a
//! second pull downloads nothing, and a store refused leaves what was there.

#![cfg(unix)]

#[path = "common/cli.rs"]
mod cli;
#[path = "common/maven.rs"]
mod fixtures;
#[path = "common/repo.rs"]
mod repo;
#[path = "common/store.rs"]
mod store;

use std::path::Path;
use std::sync::{Arc, Mutex};

use cli::Cli as _;
use fixtures::{file, module_pom, parent};
use repo::Repo;
use serde_json::Value;

fn fixture() -> Repo {
    Repo::new(&[
        file(".gitignore", "target/\n"),
        file("pom.xml", &parent(&["core"], "4", "3.5.4")),
        file("core/pom.xml", &module_pom("core", &[])),
    ])
    .clear(&[
        "MAVEN_OPTS",
        "HUSHRUN_PACKAGES_LOWER",
        "HUSHRUN_PACKAGES",
        "HUSHRUN_PACKAGES_IMAGE",
        "HUSHRUN_REGISTRY_TOKEN",
        "HUSHRUN_PACKAGES_REGISTRY_TOKEN",
    ])
}

/// A registry that serves the image layout at `layout`, read only, over plain HTTP on the
/// loopback: each blob it sends is counted.
struct LayoutRegistry {
    server: hushrun_testkit::http::Server,
    sent: Arc<Mutex<Vec<String>>>,
}

impl LayoutRegistry {
    fn serve(layout: &Path) -> LayoutRegistry {
        LayoutRegistry::serve_with(layout, None, None)
    }

    /// As [`LayoutRegistry::serve`], but answering only a request with HTTP Basic credentials
    /// whose password is `password`, and asking for them otherwise.
    fn serve_to(layout: &Path, password: Option<&str>) -> LayoutRegistry {
        LayoutRegistry::serve_with(layout, password, None)
    }

    /// \[ADR 0196\] As [`LayoutRegistry::serve`], but a blob's GET is redirected to `store`
    /// (`host:port`), as hushrun's registry sends a large layer to object storage, unless it
    /// carries `Hushrun-Layer-Stream: 1`; only those are counted as sent.
    fn serve_with(layout: &Path, password: Option<&str>, store: Option<&str>) -> LayoutRegistry {
        let store = store.map(str::to_string);
        use base64::Engine as _;
        use hushrun_testkit::http::{Reply, Response, Server};
        let layout = layout.to_path_buf();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let counted = sent.clone();
        let expected = password.map(|p| {
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("hushrun:{p}"))
            )
        });
        let server = Server::start(move |request| {
            if let Some(expected) = &expected
                && request.header("authorization") != Some(expected.as_str())
            {
                return Reply::Send(
                    Response::new(401).header("www-authenticate", "Basic realm=\"test\""),
                );
            }
            let blob = |digest: &str| {
                std::fs::read(
                    layout
                        .join("blobs/sha256")
                        .join(digest.trim_start_matches("sha256:")),
                )
                .ok()
            };
            let path = request.path.as_str();
            if path == "/v2/" {
                return Reply::Send(Response::json(200, &serde_json::json!({})));
            }
            let head = request.method == "HEAD";
            if let Some((_, reference)) = path.split_once("/manifests/") {
                let index: Value =
                    serde_json::from_slice(&std::fs::read(layout.join("index.json")).unwrap())
                        .unwrap();
                let found = index["manifests"].as_array().unwrap().iter().find(|m| {
                    m["digest"] == reference
                        || m["annotations"]["org.opencontainers.image.ref.name"] == reference
                });
                let Some(found) = found else {
                    return Reply::Send(Response::new(404));
                };
                let digest = found["digest"].as_str().unwrap();
                let bytes = blob(digest).unwrap();
                let kind = found["mediaType"].as_str().unwrap().to_string();
                let mut response = Response::bytes(200, if head { Vec::new() } else { bytes })
                    .header("docker-content-digest", digest);
                response.headers.retain(|(n, _)| n != "content-type");
                return Reply::Send(response.header("content-type", kind));
            }
            if let Some((_, digest)) = path.split_once("/blobs/") {
                if let Some(store) = &store
                    && !head
                    && request.header("hushrun-layer-stream") != Some("1")
                {
                    return Reply::Send(Response::new(307).header(
                        "location",
                        format!("http://{store}/bucket/{digest}?X-Amz-Signature=abc"),
                    ));
                }
                return Reply::Send(match blob(digest) {
                    Some(bytes) => {
                        if !head {
                            counted.lock().unwrap().push(digest.to_string());
                        }
                        Response::bytes(200, if head { Vec::new() } else { bytes })
                            .header("docker-content-digest", digest)
                    }
                    None => Response::new(404),
                });
            }
            Reply::Send(Response::new(404))
        });
        LayoutRegistry { server, sent }
    }

    /// The blobs sent since this was last asked.
    fn sent(&self) -> Vec<String> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

/// A key `hushrun keys generate` writes, and the public key's line for `hushrun.yaml`.
fn key(r: &Repo) -> (std::path::PathBuf, String) {
    let key = r.root.join("key.pem");
    let made = r
        .hushrun()
        .args(["keys", "generate", "--algorithm", "ecdsa-p256", "--out"])
        .arg(&key)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let public = r
        .hushrun()
        .args(["keys", "public", "--key"])
        .arg(&key)
        .output()
        .unwrap();
    let public = String::from_utf8_lossy(&public.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("public key: ").map(str::to_string))
        .expect("a public key");
    (key, public)
}

fn policy(signers: Option<&str>) -> String {
    let baked = signers
        .map(|key| format!("build:\n  baked:\n    signers:\n      - key: {key}\n"))
        .unwrap_or_default();
    format!(
        "version: 1\nrepository: github.com/acme/shop\n{baked}checks:\n  test:\n    run: mvn test\n"
    )
}

// covers: K-14, K-15
#[test]
fn a_store_published_as_an_image_is_pulled_into_a_fresh_sandbox_once() {
    let r = fixture();
    let (key, public) = key(&r);
    r.write("hushrun.yaml", &policy(Some(&public)));
    let cache = r.root.join("m2");
    let jar = cache.join("g/n/1/n-1.jar");
    std::fs::create_dir_all(jar.parent().unwrap()).unwrap();
    std::fs::write(&jar, b"jar").unwrap();
    let layout = r.root.join("layout");
    // K-14: no --out: baked aside, published into the layout, signed with the key.
    let baked = r
        .hushrun()
        .args([
            "packages",
            "bake",
            "--no-build",
            "--format",
            "json",
            "--oci-dir",
        ])
        .arg(&layout)
        .arg("--harvest")
        .arg(format!("maven={}", cache.display()))
        .arg("--signing-key")
        .arg(&key)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&baked.stderr).into_owned();
    assert!(baked.status.success(), "{stderr}");
    let said: Value = serde_json::from_slice(&baked.stdout).expect(&stderr);
    let identity = said["identity"].as_str().unwrap().to_string();
    let tags: Vec<&str> = said["image"]["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap())
        .collect();
    let fixed = format!("hushrun-packages-{}-{}", platform(&said), &identity[..16]);
    assert_eq!(tags[0], fixed, "{said}");
    assert!(said["image"]["uploaded"].as_bool().unwrap(), "{said}");
    let digest = said["image"]["digest"].as_str().unwrap().to_string();

    let registry = LayoutRegistry::serve(&layout);
    let image = format!("{}/acme/shop", registry.server.addr());
    let sandbox = r.root.join("sandbox").join("hushrun-packages");
    let pull = |extra: &[&str], env: &[(&str, &str)]| {
        let mut cmd = r.hushrun();
        cmd.args(["packages", "pull", "--insecure", "--tag", &fixed, "--to"])
            .arg(&sandbox)
            .args(extra);
        for (name, value) in env {
            cmd.env(name, value);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let schema = hushrun_testkit::schema::load("packages-pull.v1.schema.json");

    // --resolve: the image the tag names, nothing written.
    let resolved = r
        .hushrun()
        .args([
            "packages",
            "pull",
            "--insecure",
            "--tag",
            &fixed,
            "--image",
            &image,
            "--resolve",
        ])
        .output()
        .unwrap();
    assert!(
        resolved.status.success(),
        "{}",
        String::from_utf8_lossy(&resolved.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&resolved.stdout).trim(),
        format!("{image}@{digest}")
    );
    assert!(!sandbox.exists());

    // Pulled, by the image HUSHRUN_PACKAGES_IMAGE names, and signed by the key hushrun.yaml names.
    let (code, out, err) = pull(&["--format", "json"], &[("HUSHRUN_PACKAGES_IMAGE", &image)]);
    assert_eq!(code, 0, "{err}");
    let first: Value = serde_json::from_str(&out).expect(&err);
    hushrun_testkit::schema::assert_valid(&schema, &first);
    assert_eq!(first["state"], "pulled", "{first}");
    assert_eq!(first["identity"], identity.as_str());
    assert_eq!(first["signature"], "named", "{first}");
    assert!(err.contains("hushrun: pulled "), "{err}");
    assert!(err.contains("signed by "), "{err}");
    assert!(sandbox.join("packages.sigstore.json").is_file());
    let verified = r
        .hushrun()
        .args(["packages", "verify"])
        .env("HUSHRUN_PACKAGES_LOWER", &sandbox)
        .output()
        .unwrap();
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    // No layer or staging folder is left beside it.
    let beside: Vec<String> = std::fs::read_dir(sandbox.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(beside, ["hushrun-packages"], "{beside:?}");

    // Again: the folder holds it, so no layer is downloaded.
    registry.sent();
    let (code, out, err) = pull(&["--image", &image, "--format", "json"], &[]);
    assert_eq!(code, 0, "{err}");
    let again: Value = serde_json::from_str(&out).expect(&err);
    assert_eq!(again["state"], "already_there", "{again}");
    let layer = first_layer(&layout, &digest);
    assert!(
        !registry.sent().contains(&layer),
        "the layer was downloaded again"
    );
    // -q says nothing.
    let (code, _, err) = pull(&["--image", &image, "-q"], &[]);
    assert_eq!(code, 0);
    assert_eq!(err, "");

    // [ADR 0191] Pulled again whole (--force): the layer the folder came from isn't downloaded,
    // its files are linked from the folder, and the store checks out as a download's would.
    let (code, out, err) = pull(&["--image", &image, "--force", "--format", "json"], &[]);
    assert_eq!(code, 0, "{err}");
    let relinked: Value = serde_json::from_str(&out).expect(&err);
    hushrun_testkit::schema::assert_valid(&schema, &relinked);
    assert_eq!(relinked["state"], "pulled", "{relinked}");
    assert_eq!(relinked["downloaded_bytes"], 0, "{relinked}");
    assert!(
        relinked["layers_on_disk"].as_u64().unwrap() >= 1,
        "{relinked}"
    );
    assert!(
        !registry.sent().contains(&layer),
        "a layer on disk was downloaded"
    );
    // A file on disk that isn't what the layer holds: the check catches it, and the store is
    // pulled again whole, downloading the layer.
    let mut files = Vec::new();
    let mut stack = vec![sandbox.join("parts")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    let damaged = files.first().expect("a file of the store").clone();
    std::fs::write(&damaged, b"not what the layer holds").unwrap();
    let (code, out, err) = pull(&["--image", &image, "--force", "--format", "json"], &[]);
    assert_eq!(code, 0, "{err}");
    let whole: Value = serde_json::from_str(&out).expect(&err);
    assert_eq!(whole["layers_on_disk"], 0, "{whole}");
    assert!(
        registry.sent().contains(&layer),
        "the layer wasn't downloaded"
    );
    assert_ne!(
        std::fs::read(&damaged).unwrap(),
        b"not what the layer holds"
    );

    // hushrun.yaml names no signer and --require-signed: refused, and the folder is as it was.
    let before = std::fs::read(sandbox.join("packages.json")).unwrap();
    r.write("hushrun.yaml", &policy(None));
    let (code, _, err) = pull(&["--image", &image, "--force", "--require-signed"], &[]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("--require-signed was given"), "{err}");
    assert_eq!(
        std::fs::read(sandbox.join("packages.json")).unwrap(),
        before
    );
    // Without it, it is pulled, and the line says what a run makes of it.
    let (code, out, err) = pull(&["--image", &image, "--force", "--format", "json"], &[]);
    assert_eq!(code, 0, "{err}");
    let unchecked: Value = serde_json::from_str(&out).expect(&err);
    assert_eq!(unchecked["signature"], "not_checked", "{unchecked}");
    assert!(err.contains("HUSHRUN_PACKAGES_LOWER_UNTRUSTED=1"), "{err}");

    // A tag that names nothing replaces nothing.
    let mut cmd = r.hushrun();
    let missing = cmd
        .args([
            "packages",
            "pull",
            "--insecure",
            "--image",
            &image,
            "--platform",
            "plan9-x64",
            "--to",
        ])
        .arg(&sandbox)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(12));
    let err = String::from_utf8_lossy(&missing.stderr);
    assert!(
        err.contains("has no hushrun-packages-plan9-x64-latest"),
        "{err}"
    );
    assert_eq!(
        std::fs::read(sandbox.join("packages.json")).unwrap(),
        before
    );
}

// covers: K-15
#[test]
fn a_package_store_on_another_registry_is_pulled_with_its_own_token() {
    let r = fixture();
    r.write("hushrun.yaml", &policy(None));
    let cache = r.root.join("m2");
    let jar = cache.join("g/n/1/n-1.jar");
    std::fs::create_dir_all(jar.parent().unwrap()).unwrap();
    std::fs::write(&jar, b"jar").unwrap();
    let layout = r.root.join("layout");
    let baked = r
        .hushrun()
        .args([
            "packages",
            "bake",
            "--no-build",
            "--format",
            "json",
            "--oci-dir",
        ])
        .arg(&layout)
        .arg("--harvest")
        .arg(format!("maven={}", cache.display()))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&baked.stderr).into_owned();
    assert!(baked.status.success(), "{stderr}");
    let said: Value = serde_json::from_slice(&baked.stdout).expect(&stderr);
    let fixed = said["image"]["tags"][0].as_str().unwrap().to_string();

    // The team's registry takes only its own token, never the one for hushrun's registry.
    let registry = LayoutRegistry::serve_to(&layout, Some("packages-token"));
    let image = format!("{}/acme/shop", registry.server.addr());
    let run = |command: &str, tag: &str, env: &[(&str, &str)]| {
        let mut cmd = r.hushrun();
        cmd.args([command, "pull", "--insecure", "--resolve", "--tag", tag])
            .env("HUSHRUN_PACKAGES_IMAGE", &image)
            .args(["--image", &image]);
        for (name, value) in env {
            cmd.env(name, value);
        }
        let out = cmd.output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let packages = |env: &[(&str, &str)]| run("packages", &fixed, env);

    // Its own variable, next to build pull's token for another registry.
    let (code, err) = packages(&[
        ("HUSHRUN_PACKAGES_REGISTRY_TOKEN", "packages-token"),
        ("HUSHRUN_REGISTRY_TOKEN", "build-token"),
    ]);
    assert_eq!(code, 0, "{err}");
    // Unset, or empty: build pull's token, as before.
    let (code, err) = packages(&[("HUSHRUN_REGISTRY_TOKEN", "packages-token")]);
    assert_eq!(code, 0, "{err}");
    let (code, err) = packages(&[
        ("HUSHRUN_PACKAGES_REGISTRY_TOKEN", " "),
        ("HUSHRUN_REGISTRY_TOKEN", "packages-token"),
    ]);
    assert_eq!(code, 0, "{err}");
    // Set, it wins: the other token isn't tried.
    let (code, err) = packages(&[
        ("HUSHRUN_PACKAGES_REGISTRY_TOKEN", "build-token"),
        ("HUSHRUN_REGISTRY_TOKEN", "packages-token"),
    ]);
    assert_eq!(code, 1, "{err}");
    assert!(
        !err.contains("packages-token") && !err.contains("build-token"),
        "{err}"
    );

    // build pull never reads it: refused with it alone (exit 1), and with its own token it gets as
    // far as the tag, which names nothing (exit 12).
    let tag = "hushrun-plan9-x64-latest";
    let (code, err) = run(
        "build",
        tag,
        &[("HUSHRUN_PACKAGES_REGISTRY_TOKEN", "packages-token")],
    );
    assert_eq!(code, 1, "{err}");
    let (code, err) = run(
        "build",
        tag,
        &[("HUSHRUN_REGISTRY_TOKEN", "packages-token")],
    );
    assert_eq!(code, 12, "{err}");
}

// covers: K-15, B-240
#[test]
fn a_store_whose_layers_redirect_where_this_sandbox_cant_reach_comes_through_the_registry() {
    let r = fixture();
    r.write("hushrun.yaml", &policy(None));
    let cache = r.root.join("m2");
    let jar = cache.join("g/n/1/n-1.jar");
    std::fs::create_dir_all(jar.parent().unwrap()).unwrap();
    std::fs::write(&jar, b"jar").unwrap();
    let layout = r.root.join("layout");
    let baked = r
        .hushrun()
        .args([
            "packages",
            "bake",
            "--no-build",
            "--format",
            "json",
            "--oci-dir",
        ])
        .arg(&layout)
        .arg("--harvest")
        .arg(format!("maven={}", cache.display()))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&baked.stderr).into_owned();
    assert!(baked.status.success(), "{stderr}");
    let said: Value = serde_json::from_slice(&baked.stdout).expect(&stderr);
    let fixed = said["image"]["tags"][0].as_str().unwrap().to_string();

    // The object store the registry redirects to: a port nothing listens on, as a host a
    // sandbox's allowlist leaves out.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let store = closed.local_addr().unwrap().to_string();
    drop(closed);
    let registry = LayoutRegistry::serve_with(&layout, None, Some(&store));
    let image = format!("{}/acme/shop", registry.server.addr());
    let sandbox = r.root.join("sandbox").join("hushrun-packages");
    let out = r
        .hushrun()
        .args(["packages", "pull", "--insecure", "--format", "json"])
        .args(["--tag", &fixed, "--image", &image, "--to"])
        .arg(&sandbox)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "{err}");
    let pulled: Value = serde_json::from_slice(&out.stdout).expect(&err);
    let schema = hushrun_testkit::schema::load("packages-pull.v1.schema.json");
    hushrun_testkit::schema::assert_valid(&schema, &pulled);
    assert_eq!(pulled["state"], "pulled", "{pulled}");
    assert!(sandbox.join("packages.json").is_file());
    // Every blob came through the registry, asked with the header.
    let layer = first_layer(&layout, said["image"]["digest"].as_str().unwrap());
    assert!(registry.sent().contains(&layer));
    // One line, naming the host that couldn't be reached.
    let lines: Vec<&str> = err.lines().filter(|l| l.contains(&store)).collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(lines[0].starts_with("hushrun: "), "{err}");
    assert!(
        lines[0].contains(registry.server.addr().to_string().as_str()),
        "{err}"
    );
}

// covers: K-14
#[test]
fn the_backends_registry_without_a_ci_credential_is_refused_before_anything_bakes() {
    let r = fixture();
    let out = r
        .hushrun()
        .args(["packages", "bake", "--no-build", "--oci", "hushrun"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no backend is named here"), "{err}");
    assert!(!err.contains("packages: baked"), "{err}");
    let out = r
        .hushrun()
        .args([
            "packages",
            "bake",
            "--no-build",
            "--oci",
            "registry.hushrun.com/acme/shop",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    // A backend is named, and this run has no CI job's credential for it: said, before the bake.
    let out = r
        .hushrun()
        .env("HUSHRUN_BACKEND", "https://hushrun.com/o/acme")
        .args(["packages", "bake", "--no-build", "--oci", "hushrun"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("only CI publishes"), "{err}");
    assert!(err.contains("--oci-dir"), "{err}");
}

/// The platform the bake's tags name, from its JSON's first tag.
fn platform(said: &Value) -> String {
    let tag = said["image"]["tags"][0].as_str().unwrap();
    let rest = tag.strip_prefix("hushrun-packages-").unwrap();
    rest.rsplit_once('-').unwrap().0.to_string()
}

/// The digest of the one layer of the image `digest` in `layout`.
fn first_layer(layout: &Path, digest: &str) -> String {
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(
            layout
                .join("blobs/sha256")
                .join(digest.trim_start_matches("sha256:")),
        )
        .unwrap(),
    )
    .unwrap();
    manifest["layers"][0]["digest"]
        .as_str()
        .unwrap()
        .to_string()
}
