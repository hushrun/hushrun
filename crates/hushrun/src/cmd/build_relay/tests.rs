//! The relay against the fake build protocol: every row of the outbox's table, and each guard of
//! B-26 to B-34 that a wrong relay would break.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hushrun_attest::SigningKey;
use hushrun_build::model::{Class as LocalClass, Kind, Mode};
use hushrun_build::origin::{Identity, Origin, Vouch, fingerprint};
use hushrun_build::outbox::{Marker, Outbox};
use hushrun_build::relay::{Answer, Request};
use hushrun_build::store::{NewFile, Store};
use hushrun_core::Digest;
use hushrun_core::blocks::{self, Hex32, Pair};
use hushrun_testkit::fake_build::{FakeBuild, route};
use serde_json::json;

use super::{Config, KIND, Relay, Tuning};

/// A machine: a store, and the session folder a check binds its socket in.
struct Machine {
    _dir: tempfile::TempDir,
    store: Store,
    session: PathBuf,
}

fn machine() -> Machine {
    let dir = tempfile::Builder::new().prefix("m").tempdir().unwrap();
    let store = Store::new(&dir.path().join("build"));
    let session = dir.path().join("s");
    std::fs::create_dir_all(&session).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    Machine {
        _dir: dir,
        store,
        session,
    }
}

fn tuning() -> Tuning {
    Tuning {
        open: Duration::from_secs(2),
        lookup: Duration::from_secs(5),
        rest: Duration::from_secs(30),
        close: Duration::from_secs(2),
        downloads: 8,
        tick: Duration::from_millis(5),
        spill: super::pack::IN_MEMORY,
    }
}

fn access(fake: &FakeBuild, token: &str) -> crate::results::BuildAccess {
    access_at(&fake.url(), &fake.origin(), token)
}

/// [`access`], to the fake at `base`, whose origin is `host`.
fn access_at(base: &str, host: &str, token: &str) -> crate::results::BuildAccess {
    crate::results::BuildAccess {
        base: base.into(),
        host: host.into(),
        org: "acme".into(),
        credential: Some(crate::results::BuildCredential::Token(token.into())),
        agent: token.starts_with("hra_"),
        machine: Some(crate::machine::Machine {
            key: SigningKey::generate_p256().unwrap(),
            source: "test".into(),
        }),
        shares: true,
        answered: true,
    }
}

fn start(fake: &FakeBuild, m: &Machine, change: impl FnOnce(&mut Config)) -> Arc<Relay> {
    start_at(m.store.clone(), access(fake, FakeBuild::TOKEN), change)
}

fn start_at(
    store: Store,
    access: crate::results::BuildAccess,
    change: impl FnOnce(&mut Config),
) -> Arc<Relay> {
    let mut config = Config {
        store,
        access,
        repository: Some("github.com/acme/shop".into()),
        commit: None,
        platform: "aarch64-apple-darwin".into(),
        compiler: None,
        caller: hushrun_build::share::Caller::Person { signed_in: true },
        local: Mode::On,
        own: Mode::On,
        min_free_gb: 0,
        keep_days: 15,
        tuning: tuning(),
        saved: None,
        open_decides: false,
    };
    change(&mut config);
    Arc::new(Relay::start(config).unwrap())
}

fn begin(relay: &Arc<Relay>, m: &Machine) {
    relay
        .begin_check(&m.session, None, None, &|_| None)
        .unwrap();
}

/// Waits on `done`, at most 20 seconds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn answering(relay: &Arc<Relay>) -> bool {
    matches!(relay.state().phase, super::Phase::Answering)
}

fn ask(relay: &Arc<Relay>, request: Request) -> Answer {
    relay.runtime.block_on(relay.clone().answer(request))
}

/// A library block in `store`, `size` bytes of `seed`, built here by `by`.
fn block(store: &Store, seed: u8, size: usize, by: Option<Identity>) -> (Digest, Digest) {
    let key = Digest::of(&[seed, 1]);
    let step = Digest::of(&[seed, 2]);
    let dir = store.root().with_file_name(format!("src-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("liba.rlib");
    // Bytes that don't compress to nothing, so sizes on the wire mean something.
    let bytes: Vec<u8> = (0..size)
        .map(|i| Digest::of(&[seed, (i / 32) as u8, (i / 8192) as u8]).as_bytes()[i % 32])
        .collect();
    std::fs::write(&file, &bytes).unwrap();
    let description = json!({"step": step, "class": "library", "repository": "github.com/acme/shop", "rustc_ms": 1000, "built_ms": 1});
    let origin = Origin::built_here("1-1", by);
    store
        .publish_with_origin(
            &key,
            &description,
            &[NewFile {
                name: "liba.rlib".into(),
                source: file,
            }],
            &origin,
            SystemTime::now(),
        )
        .unwrap();
    (key, step)
}

fn me(fake: &FakeBuild) -> Identity {
    Identity {
        host: fake.origin(),
        org: "acme".into(),
        credential: fingerprint(FakeBuild::TOKEN),
    }
}

fn built(key: Digest, step: Digest) -> Request {
    Request::Built {
        key,
        step,
        class: LocalClass::Library,
        portable: true,
        bound: false,
        cost_ms: 1000,
    }
}

fn address(key: &Digest) -> Hex32 {
    blocks::address(KIND, key.as_bytes())
}

fn waiting(m: &Machine) -> Vec<Marker> {
    Outbox::new(&m.store).waiting()
}

// covers: B-26
#[test]
fn a_question_before_open_answers_waits_for_it_and_is_answered_as_after() {
    // ADR 0144: `open` answers late; a fetch asked before it answers waits for it, then gets
    // the block, as it would have once `open` had answered: what cargo's first compiles reuse
    // never depends on how fast the run started.
    let fake = FakeBuild::start();
    let crates = served(&fake, 1, 5_000, 2_000);
    fake.delay(route::OPEN, Duration::from_millis(1500));
    let m = machine();
    let relay = start(&fake, &m, |c| c.tuning.open = Duration::from_secs(10));
    begin(&relay, &m);
    let (key, step) = crates[0];
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::Ready { key });
    relay.end_check(&[]);

    // A server silent on `open` past its silence, twice: `open` failed, and every question is
    // a miss.
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_secs(10));
    let m = machine();
    let relay = start(&fake, &m, |c| c.tuning.open = Duration::from_millis(300));
    begin(&relay, &m);
    let (key, step) = (Digest::of(b"k"), Digest::of(b"s"));
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::None);
    assert_eq!(ask(&relay, Request::Hints { step }), Answer::None);
    assert!(matches!(relay.state().phase, super::Phase::Stopped(_)));
    relay.end_check(&[]);
}

// covers: B-26, B-28, B-29, B-32
#[test]
fn a_block_built_here_goes_up_and_another_machine_reuses_it() {
    let fake = FakeBuild::start();
    let a = machine();
    let relay = start(&fake, &a, |_| {});
    begin(&relay, &a);
    until("open", || answering(&relay));
    let (key, step) = block(&a.store, 1, 300_000, Some(me(&fake)));
    a.store
        .add_hint(&step, b"{\"hint\":1}", SystemTime::now())
        .unwrap();
    assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || waiting(&a).is_empty());
    let lines = relay.end_check(&[]);
    assert!(lines.is_empty(), "{lines:?}");
    let row = fake.block(address(&key)).unwrap();
    assert_eq!(row.hint_address, Some(address(&step)));
    // Its hint went with it, sealed with the first key.
    let sealed = fake.hints(address(&step));
    assert_eq!(sealed.len(), 1);
    assert_eq!(
        blocks::pack::open_hint(step.as_bytes(), &sealed[0]),
        Some(b"{\"hint\":1}".to_vec())
    );
    // The pack is the same bytes when packed again: what a retry sends.
    let again = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
    assert_eq!(
        again.pack.bytes().unwrap(),
        fake.object(address(&key)).unwrap()
    );

    // Another machine, with an empty store: a wrapper with the key gets it, recorded as a
    // download with the server's word for it.
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::Ready { key });
    let block = b.store.block(&key).unwrap().unwrap();
    assert_eq!(
        std::fs::read(&block.files[0].path).unwrap(),
        std::fs::read(a.store.block(&key).unwrap().unwrap().files[0].path.clone()).unwrap()
    );
    let origin = b.store.origin(&key).unwrap();
    assert!(origin.downloaded_only());
    assert_eq!(origin.vouched[0].scope, "person/1");
    // The record in the pack was normalized: no repository, date or compile time of A's.
    assert_eq!(block.description["repository"], "github.com/acme/shop");
    assert_ne!(block.description["built_ms"], 1);
    // A downloaded block never goes up.
    assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    assert!(waiting(&b).is_empty());
}

// covers: B-29
#[test]
fn every_row_of_the_outbox() {
    struct Row {
        begin: Option<serde_json::Value>,
        commit: Option<&'static str>,
        put_fails: bool,
        /// The marker waits again (true) or is done (false).
        waits: bool,
        discarded: bool,
    }
    let rows = [
        (
            "put, stored",
            Row {
                begin: None,
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "have",
            Row {
                begin: Some(json!({"answer":"have","scope":"person/1"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "too_large",
            Row {
                begin: Some(json!({"answer":"refused","reason":"too_large"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "unsupported",
            Row {
                begin: Some(json!({"answer":"refused","reason":"unsupported"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "no_scope",
            Row {
                begin: Some(json!({"answer":"refused","reason":"no_scope"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "suspended",
            Row {
                begin: Some(json!({"answer":"refused","reason":"suspended"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: false,
            },
        ),
        (
            "differs at begin",
            Row {
                begin: Some(json!({"answer":"refused","reason":"differs"})),
                commit: None,
                put_fails: false,
                waits: false,
                discarded: true,
            },
        ),
        (
            "busy",
            Row {
                begin: Some(json!({"answer":"refused","reason":"busy"})),
                commit: None,
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "over_allowance",
            Row {
                begin: Some(json!({"answer":"refused","reason":"over_allowance"})),
                commit: None,
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "too_many_uploads",
            Row {
                begin: Some(json!({"answer":"refused","reason":"too_many_uploads"})),
                commit: None,
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "a refusal this version doesn't know",
            Row {
                begin: Some(json!({"answer":"refused","reason":"new_word"})),
                commit: None,
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "an answer this version doesn't know",
            Row {
                begin: Some(json!({"answer":"later"})),
                commit: None,
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "commit missing",
            Row {
                begin: None,
                commit: Some("missing"),
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "commit gone",
            Row {
                begin: None,
                commit: Some("gone"),
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "commit unknown",
            Row {
                begin: None,
                commit: Some("later"),
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            // The upload arrived broken: the block here is good, and goes again later.
            "commit differs",
            Row {
                begin: None,
                commit: Some("differs"),
                put_fails: false,
                waits: true,
                discarded: false,
            },
        ),
        (
            "an expired link",
            Row {
                begin: None,
                commit: None,
                put_fails: true,
                waits: true,
                discarded: false,
            },
        ),
    ];
    for (name, row) in rows {
        let fake = FakeBuild::start();
        let m = machine();
        let (key, step) = block(&m.store, 7, 10_000, Some(me(&fake)));
        if let Some(answer) = &row.begin {
            fake.force_begin(address(&key), answer.clone(), 1);
        }
        if let Some(word) = row.commit {
            fake.force_commit(address(&key), word, 1);
        }
        if row.put_fails {
            fake.fail(route::STORE_PUT, 403, 1);
        }
        let relay = start(&fake, &m, |_| {});
        begin(&relay, &m);
        until("open", || answering(&relay));
        ask(&relay, built(key, step));
        let tried = |fake: &FakeBuild| {
            fake.count(route::BEGIN) >= 1
                && (row.begin.is_some() || fake.count(route::STORE_PUT) >= 1)
                && (row.begin.is_some() || row.put_fails || fake.count(route::COMMIT) >= 1)
        };
        until(name, || {
            tried(&fake)
                && Outbox::new(&m.store).waiting().len() == usize::from(row.waits)
                && no_claims(&m)
        });
        let lines = relay.end_check(&[]);
        let left = waiting(&m);
        assert_eq!(left.len(), usize::from(row.waits), "{name}");
        if row.waits {
            assert!(left[0].not_before_ms > 0, "{name}: waits with a date");
        }
        assert_eq!(
            m.store.block(&key).unwrap().is_none(),
            row.discarded,
            "{name}: the local block"
        );
        // A block discarded here is never silent.
        let said: Vec<&String> = lines.iter().filter(|l| l.contains("discarded")).collect();
        if row.discarded {
            assert_eq!(
                said,
                [&"build: 1 block built here was discarded: the repository's trusted copy has other bytes, and is served in its place".to_string()],
                "{name}"
            );
        } else {
            assert!(said.is_empty(), "{name}: {lines:?}");
        }
    }
}

fn no_claims(m: &Machine) -> bool {
    let claimed = m.store.root().join("outbox/claimed");
    std::fs::read_dir(&claimed).map_or(true, |runs| {
        runs.flatten()
            .all(|run| std::fs::read_dir(run.path()).map_or(true, |mut e| e.next().is_none()))
    })
}

// covers: B-29, B-49
#[test]
fn a_put_a_stopped_command_cuts_off_counts_a_cut_off_and_the_third_drops_it() {
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = block(&m.store, 9, 400_000, Some(me(&fake)));
    // 400 kB at 20 kB/s: the PUT is under way when each run is asked to stop.
    fake.throttle_store(20_000);
    for n in 1..=3u32 {
        let relay = start(&fake, &m, |_| {});
        begin(&relay, &m);
        until("open", || answering(&relay));
        if n == 1 {
            ask(&relay, built(key, step));
        }
        until("put under way", || !relay.state().puts.is_empty());
        relay.ask_to_stop();
        relay.end_check(&[]);
        // Each run tried once, and its stopped end cut the PUT off before it arrived whole: no
        // claim is left behind.
        assert_eq!(fake.count(route::BEGIN), n as usize);
        assert_eq!(fake.count(route::STORE_PUT), 0);
        assert!(no_claims(&m), "run {n} left its claim");
        let left = waiting(&m);
        if n < 3 {
            assert_eq!(left.len(), 1);
            assert_eq!(left[0].cutoffs, n);
        } else {
            assert!(left.is_empty(), "the third cut-off drops the marker");
        }
    }
    // Dropped, not stored and not discarded: the block stays here, and nothing goes up again.
    assert!(
        fake.block(address(&key))
            .is_none_or(|b| b.state != hushrun_testkit::fake_build::BlockState::Stored)
    );
    assert!(m.store.block(&key).unwrap().is_some());
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    assert!(waiting(&m).is_empty() && no_claims(&m));
    relay.end_check(&[]);
    assert_eq!(fake.count(route::BEGIN), 3);
}

// covers: B-29
#[test]
fn killing_the_relay_after_begin_and_running_again_ends_with_the_block_stored() {
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = block(&m.store, 11, 50_000, Some(me(&fake)));
    let marker = Marker::new(
        key,
        step,
        LocalClass::Library,
        1000,
        me(&fake),
        None,
        SystemTime::now(),
    );
    let outbox = Outbox::new(&m.store);
    outbox.add(&marker).unwrap();
    // A relay that died after `begin`: its claim is left, and the server's row is uploading.
    let dead = "1-999999999";
    outbox.claim(dead, &key).unwrap().unwrap();
    let packed = super::pack::pack_block(&m.store, &key, &m.session).unwrap();
    let body = blocks::BeginRequest {
        kind: KIND.into(),
        blocks: vec![blocks::BeginBlock {
            address: address(&key),
            hint_address: Some(address(&step)),
            bytes: packed.sealed.bytes,
            pack_sha256: packed.sealed.sha256,
            outputs: packed.outputs,
            class: blocks::Class::Library,
            cost_ms: 1000,
        }],
        repository: None,
        commit: None,
    };
    let client = super::http::Client::new(
        &fake.url(),
        super::credential::Credential::Token(FakeBuild::TOKEN.into()),
        false,
    )
    .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let answered: super::http::Answered<blocks::BeginResponse> = rt
        .block_on(client.post(
            blocks::BEGIN_PATH,
            &body,
            Duration::from_secs(5),
            Some("sha256:00 AAAA".into()),
        ))
        .unwrap();
    assert!(matches!(
        answered.body.blocks[0].answer,
        blocks::Answer::Put { .. }
    ));
    // The next run takes the claim back, packs the same bytes, and the server takes them.
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || waiting(&m).is_empty() && no_claims(&m));
    relay.end_check(&[]);
}

/// Set in the process [`a_relay_that_panics_mid_run_leaves_misses_and_the_next_run_cleans_up`]
/// starts to be the run that panics: the store, the session folder, the fake's URL and origin,
/// one a line.
const PANICKING_RUN: &str = "HUSHRUN_TEST_PANICKING_RUN";

// covers: B-29, B-31
#[test]
fn the_end_of_a_command_waits_for_a_slow_put_to_its_end_and_closes_with_it() {
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = block(&m.store, 19, 400_000, Some(me(&fake)));
    // ADR 0144: 400 kB at 100 kB/s takes four seconds, on any machine, past every bound the end
    // of a command used to have on a person's machine. The end waits for the store's answer,
    // and the manifest names the block.
    fake.throttle_store(100_000);
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(&relay, built(key, step));
    until("put under way", || !relay.state().puts.is_empty());
    let built_here = hushrun_build::session::Entry {
        go: None,
        step: Some(step),
        portable: Some(hushrun_build::portable::Portability {
            portable: true,
            ..Default::default()
        }),
        ..go_entry(key, hushrun_build::model::Outcome::BuiltAndStored)
    };
    relay.end_check(&[built_here]);
    assert_eq!(fake.count(route::STORE_PUT), 1);
    assert!(
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    );
    assert!(waiting(&m).is_empty() && no_claims(&m));
    let closes = fake.closes();
    assert_eq!(closes.len(), 1);
    assert!(
        closes[0]
            .manifest
            .iter()
            .any(|pair| pair.1 == address(&key)),
        "{:?}",
        closes[0].manifest
    );
}

// covers: B-14, B-26, B-29
#[cfg(unix)]
#[test]
fn a_relay_that_panics_mid_run_leaves_misses_and_the_next_run_cleans_up() {
    if let Ok(world) = std::env::var(PANICKING_RUN) {
        return panicking_run(&world);
    }
    let fake = FakeBuild::start();
    let m = machine();
    let (key, _) = block(&m.store, 13, 50_000, Some(me(&fake)));
    // The run that panics is a process of its own, which is dead when the next run starts, as
    // a `hushrun run` is.
    let world = [
        m.store.root().display().to_string(),
        m.session.display().to_string(),
        fake.url(),
        fake.origin(),
    ]
    .join("\n");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "cmd::build_relay::tests::a_relay_that_panics_mid_run_leaves_misses_and_the_next_run_cleans_up",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(PANICKING_RUN, world)
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    assert!(said.contains("the test's panic: a fetch"), "{said}");
    assert!(said.contains("the test's panic: an upload"), "{said}");
    // Its `begin` was answered, and its end still sent `close`.
    assert_eq!(fake.count(route::BEGIN), 1);
    assert_eq!(fake.count(route::STORE_PUT), 0);
    assert_eq!(fake.count(route::CLOSE), 1, "{said}");
    // What the dead run left: its claim, its packs and its folder.
    let claimed = m.store.root().join("outbox/claimed");
    let runs: Vec<String> = std::fs::read_dir(&claimed)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let dead = &runs[0];
    assert!(
        claimed
            .join(dead)
            .join(format!("{}.json", key.hex()))
            .is_file()
    );
    assert!(!walk(&m.store.root().join("outbox/tmp").join(dead)).is_empty());
    assert!(m.store.root().join("relays").join(dead).is_dir());
    assert!(waiting(&m).is_empty());

    // The next run: the claim waits again and the dead run's folders are gone as it starts,
    // then the block goes up.
    let relay = start(&fake, &m, |_| {});
    assert_eq!(waiting(&m).len(), 1);
    assert!(no_claims(&m));
    for top in ["relays", "incoming", "outbox/tmp"] {
        assert!(!m.store.root().join(top).join(dead).exists(), "{top}");
    }
    begin(&relay, &m);
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || waiting(&m).is_empty() && no_claims(&m));
    relay.end_check(&[]);
}

/// The run that panics, in a process of its own: a wrapper's fetch panics the thread answering
/// it, and the upload loop panics once `begin` answered. The wrappers get misses, and the end
/// of the command takes no longer than one with nothing to wait for.
#[cfg(unix)]
fn panicking_run(world: &str) {
    use std::sync::atomic::Ordering;
    let lines: Vec<&str> = world.lines().collect();
    let [store, session, base, host] = lines[..] else {
        panic!("{world}")
    };
    let store = Store::new(Path::new(store));
    let session = Path::new(session);
    super::fault::FETCH.store(true, Ordering::Relaxed);
    super::fault::UPLOAD.store(true, Ordering::Relaxed);
    let relay = start_at(
        store.clone(),
        access_at(base, host, FakeBuild::TOKEN),
        |c| {
            // Packs go to a file in the run's folder, where a panic leaves them.
            c.tuning.spill = 1 << 10;
            c.tuning.close = Duration::from_secs(3);
        },
    );
    let share = relay.begin_check(session, None, None, &|_| None).unwrap();
    until("open", || answering(&relay));
    let wait = hushrun_build::relay::WAIT;
    let (key, step) = (Digest::of(&[13, 1]), Digest::of(&[13, 2]));
    // A wrapper's fetch: the thread answering it panics, and the wrapper has a miss, the
    // connection's end, with no heartbeat left to keep it waiting.
    let fetch = Request::Fetch {
        step,
        keys: vec![key],
        class: LocalClass::Library,
        local_ms: None,
    };
    assert_eq!(hushrun_build::relay::ask(&share.socket, &fetch, wait), None);
    // What a compile built: taken, claimed, begun, and then the upload loop panics.
    assert_eq!(
        hushrun_build::relay::ask(&share.socket, &built(key, step), wait),
        Some(Answer::Ok)
    );
    until("the upload loop's panic", || {
        super::fault::UPLOAD_PANICKED.load(Ordering::Relaxed)
    });
    // The relay still answers the next wrapper.
    assert!(hushrun_build::relay::ask(&share.socket, &Request::Hints { step }, wait).is_some());
    // The end doesn't wait for a loop that is gone (it has no deadline: one that waited would
    // never return), and `close` is sent.
    relay.end_check(&[]);
}

// covers: B-29, B-32
#[test]
fn a_marker_goes_up_only_from_the_host_org_and_credential_that_built_it() {
    let fake = FakeBuild::start();
    let m = machine();
    // Built in another org, under an agent token, and only downloaded: none goes up.
    let other_org = Identity {
        org: "other".into(),
        ..me(&fake)
    };
    let agent = Identity {
        credential: fingerprint(FakeBuild::AGENT_TOKEN),
        ..me(&fake)
    };
    let (k1, s1) = block(&m.store, 21, 5_000, Some(other_org.clone()));
    let (k2, s2) = block(&m.store, 22, 5_000, Some(agent.clone()));
    let (k3, s3) = (Digest::of(b"downloaded"), Digest::of(b"downloaded step"));
    {
        let src = m.store.root().with_file_name("dl");
        std::fs::write(&src, b"bytes").unwrap();
        m.store
            .publish_with_origin(
                &k3,
                &json!({"step": s3}),
                &[NewFile {
                    name: "liba.rlib".into(),
                    source: src,
                }],
                &Origin::downloaded(Vouch {
                    host: fake.origin(),
                    org: "acme".into(),
                    repository: String::new(),
                    scope: "person/2".into(),
                    outputs: Hex32([0; 32]),
                    date_ms: 0,
                    word: hushrun_build::origin::Word::Served,
                }),
                SystemTime::now(),
            )
            .unwrap();
    }
    // Markers an earlier run left in other orgs and under the agent wait in the outbox.
    let outbox = Outbox::new(&m.store);
    outbox
        .add(&Marker::new(
            k1,
            s1,
            LocalClass::Library,
            1,
            other_org,
            None,
            SystemTime::now(),
        ))
        .unwrap();
    outbox
        .add(&Marker::new(
            k2,
            s2,
            LocalClass::Library,
            1,
            agent,
            None,
            SystemTime::now(),
        ))
        .unwrap();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    for (k, s) in [(k1, s1), (k2, s2), (k3, s3)] {
        ask(&relay, built(k, s));
    }
    // One of ours, sent, shows the loop ran past them.
    let (k4, s4) = block(&m.store, 24, 5_000, Some(me(&fake)));
    ask(&relay, built(k4, s4));
    until("ours stored", || {
        fake.block(address(&k4))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("ours done", || no_claims(&m));
    relay.end_check(&[]);
    let begun: Vec<Hex32> = fake
        .begins()
        .iter()
        .flat_map(|b| b.blocks.iter().map(|b| b.address))
        .collect();
    assert_eq!(begun, vec![address(&k4)]);
    assert_eq!(waiting(&m).len(), 2, "the other org's and the agent's stay");
}

// covers: B-30
#[test]
fn a_warm_machine_downloads_nothing() {
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = block(&m.store, 31, 50_000, Some(me(&fake)));
    let packed = super::pack::pack_block(&m.store, &key, &m.session).unwrap();
    fake.put_block(
        address(&key),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::Library,
    );
    m.store.add_hint(&step, b"hint", SystemTime::now()).unwrap();
    fake.set_manifest(vec![Pair(address(&step), address(&key))]);
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.end_check(&[]);
    assert_eq!(fake.count(route::LOOKUP), 0);
    assert_eq!(fake.count(route::HINTS_LOOKUP), 0);
    assert_eq!(fake.served_bytes(), 0);
}

// covers: B-26
#[test]
fn a_store_host_that_cant_be_reached_is_named_once_and_nothing_more() {
    let fake = FakeBuild::start();
    let a = machine();
    let mut pairs = Vec::new();
    for seed in [61u8, 62, 63] {
        let (key, step) = block(&a.store, seed, 20_000, Some(me(&fake)));
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            address(&key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            5000,
            blocks::Class::Library,
        );
        pairs.push(Pair(address(&step), address(&key)));
    }
    fake.set_manifest(pairs.clone());
    // The backend answers; its links point at a host nothing listens on, and it sends no pack
    // itself (a server from before `get`, ADR 0202).
    fake.set_store_origin("http://127.0.0.1:9");
    fake.fail(route::GET, 404, usize::MAX);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let step = Digest::of(&[61, 2]);
    let _ = ask(&relay, Request::Hints { step });
    until("downloads failed", || {
        let state = relay.state();
        state.fetches.len() == pairs.len()
            && state
                .fetches
                .values()
                .all(|f| f.state == super::Download::Dropped)
    });
    let lines = relay.end_check(&[]);
    let named: Vec<&String> = lines.iter().filter(|l| l.contains("127.0.0.1")).collect();
    assert_eq!(named.len(), 1, "{lines:?}");
    assert_eq!(
        named[0],
        "build: the shared store's host, 127.0.0.1, can't be reached from here: where this network allows only some hosts, allow 127.0.0.1 to reuse what other machines built"
    );
    // No link, path or object name reaches any line.
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("/store/") || l.contains("person")),
        "{lines:?}"
    );
}

// covers: B-26
#[test]
fn a_store_link_is_named_by_its_host_alone() {
    assert_eq!(
        super::store_host(
            "https://acct.r2.cloudflarestorage.com/blocks/person/1/ab?X-Amz-Signature=deadbeef&X-Amz-Credential=key"
        )
        .as_deref(),
        Some("acct.r2.cloudflarestorage.com")
    );
    assert_eq!(
        super::store_host("https://user:secret@store.example:8443/o?sig=1").as_deref(),
        Some("store.example")
    );
    assert_eq!(super::store_host("not a link"), None);
}

// covers: B-30
#[test]
fn a_cold_machine_prefetches_the_manifest_s_libraries_and_opens_them_when_asked() {
    let fake = FakeBuild::start();
    let a = machine();
    let (key, step) = block(&a.store, 41, 200_000, Some(me(&fake)));
    let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
    fake.put_block(
        address(&key),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        5000,
        blocks::Class::Library,
    );
    let hint = blocks::pack::seal_hint(step.as_bytes(), b"{\"a hint\":1}").unwrap();
    fake.seed_hint(address(&step), &hint);
    fake.set_manifest(vec![Pair(address(&step), address(&key))]);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    // C4: nothing is fetched until a wrapper misses.
    assert_eq!(fake.count(route::HINTS_LOOKUP), 0);
    assert_eq!(fake.count(route::LOOKUP), 0);
    // The first wrapper that misses starts it, and its answer comes from the prefetch's.
    assert_eq!(
        ask(&relay, Request::Hints { step }),
        Answer::Hints { count: 1 }
    );
    until("prefetched", || {
        relay
            .state()
            .fetches
            .get(&address(&key))
            .is_some_and(|f| matches!(f.state, super::Download::Arrived(_)))
    });
    assert_eq!(fake.count(route::HINTS_LOOKUP), 1);
    // Nothing is in the store until a wrapper brings the key.
    assert!(b.store.block(&key).unwrap().is_none());
    assert_eq!(
        b.store.shared_hints(&step),
        vec![b"{\"a hint\":1}".to_vec()]
    );
    assert_eq!(
        fake.count(route::HINTS_LOOKUP),
        1,
        "the prefetch's answer served it"
    );
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::Ready { key });
    assert!(b.store.block(&key).unwrap().is_some());
    relay.end_check(&[]);
}

/// The description of a block of `class` whose one linked output is `output`.
#[cfg(unix)]
fn linked_description(
    class: LocalClass,
    output: &str,
    step: Digest,
) -> hushrun_build::description::Description {
    use hushrun_build::description::{Description, Output, OutputKind, StoredDepInfo};
    let messages = hushrun_build::messages::Recorder::new(
        Vec::new(),
        hushrun_build::messages::Form::new(Some("json"), None, None),
    )
    .finish()
    .store(|p| p.to_string());
    Description {
        schema: hushrun_build::description::SCHEMA.into(),
        repository: Some("github.com/acme/shop".into()),
        class,
        crate_name: "build_script_build".into(),
        package: Some("shop".into()),
        step,
        origin: step,
        place: hushrun_build::key::PlaceKind::Anywhere,
        portability: hushrun_build::portable::Portability {
            portable: true,
            reasons: Vec::new(),
            externs: Vec::new(),
            variables: Vec::new(),
            proof: Default::default(),
            link_environment: None,
        },
        outputs: vec![Output {
            name: output.into(),
            kind: OutputKind::Link,
            metadata: None,
        }],
        dep_info: StoredDepInfo {
            targets: Vec::new(),
            files: Vec::new(),
            env: Vec::new(),
        },
        messages,
        rustc_ms: 1000,
        built_ms: 1,
        link_environment: None,
    }
}

// covers: B-28
#[cfg(unix)]
#[test]
fn an_unpacked_program_is_runnable_only_where_the_umask_lets_it_be_read() {
    use std::os::unix::fs::PermissionsExt as _;
    // The reader writes each file under this process's umask, as rustc writes its program: under
    // `umask 077` a file comes out 0600, and the program rustc would link is 0700, not 0755. The
    // umask is the process's, so the test gives the file that mode rather than change it under
    // the tests running beside it. A library's linked output is data and gets no run bit.
    let dir = tempfile::tempdir().unwrap();
    let step = Digest::of(b"its first key");
    for (class, output, before, after) in [
        (
            LocalClass::BuildScript,
            "build_script_build-0123",
            0o600,
            0o700,
        ),
        (LocalClass::Program, "shop-0123", 0o640, 0o750),
        (
            LocalClass::BuildScript,
            "build_script_build-0123",
            0o644,
            0o755,
        ),
        (LocalClass::Library, "libshop-0123.rlib", 0o600, 0o600),
    ] {
        let file = dir.path().join(output);
        std::fs::write(&file, b"\x7fELF a program").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(before)).unwrap();
        let description = linked_description(class, output, step).to_value().unwrap();
        super::pack::linked_outputs_executable(&description, &[(output.into(), file.clone())])
            .unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, after, "{class:?} {before:o}: {mode:o}");
    }
}

// covers: B-12, B-28, B-64
#[cfg(unix)]
#[test]
fn a_downloaded_build_script_is_a_program_cargo_can_start() {
    use std::os::unix::fs::PermissionsExt as _;
    // A pack keeps no file modes: a build script stored here as rustc wrote it (with its run
    // bit) and downloaded on another machine must come out of that machine's store runnable,
    // since cargo starts it itself.
    let fake = FakeBuild::start();
    let a = machine();
    let key = Digest::of(b"a build script");
    let step = Digest::of(b"its first key");
    let dir = a.store.root().with_file_name("script-src");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("build_script_build-0123");
    std::fs::write(&file, b"\x7fELF a program").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let description = linked_description(LocalClass::BuildScript, "build_script_build-0123", step);
    a.store
        .publish_with_origin(
            &key,
            &description.to_value().unwrap(),
            &[NewFile {
                name: "build_script_build-0123".into(),
                source: file,
            }],
            &Origin::built_here("1-1", Some(me(&fake))),
            SystemTime::now(),
        )
        .unwrap();
    let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
    fake.put_block(
        address(&key),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::BuildScript,
    );
    fake.set_manifest(vec![Pair(address(&step), address(&key))]);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::BuildScript,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::Ready { key });
    let block = b.store.block(&key).unwrap().expect("published");
    let mode = std::fs::metadata(&block.files[0].path)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "{mode:o}");
    relay.end_check(&[]);
}

// covers: B-32
#[test]
fn a_second_run_s_download_of_a_block_already_downloaded_leaves_its_folder_in_place() {
    // Two runs on one store fetch one block at once: the second publish found the first's
    // block there and replaced it, moving the folder away while the first run's wrapper copied
    // from it; that compile then ran as asked, without the remaps (the review's B6). The same
    // outputs now stay where they are, with the second run's vouch.
    use std::os::unix::fs::MetadataExt as _;
    let fake = FakeBuild::start();
    let a = machine();
    let (key, step) = block(&a.store, 43, 50_000, Some(me(&fake)));
    let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
    fake.put_block(
        address(&key),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        5000,
        blocks::Class::Library,
    );
    let b = machine();
    let fetch = |relay: &Arc<Relay>| {
        ask(
            relay,
            Request::Fetch {
                step,
                keys: vec![key],
                class: LocalClass::Library,
                local_ms: None,
            },
        )
    };
    let first = start(&fake, &b, |_| {});
    begin(&first, &b);
    until("open", || answering(&first));
    assert_eq!(fetch(&first), Answer::Ready { key });
    let folder = |store: &Store| {
        let block = store.block(&key).unwrap().unwrap();
        std::fs::metadata(&block.files[0].path).unwrap().ino()
    };
    let before = folder(&b.store);
    let vouched = b.store.origin(&key).unwrap().vouched[0].date_ms;
    first.end_check(&[]);
    // The second run looked the block up before the first published it, as at once.
    let second = start(&fake, &b, |_| {});
    begin(&second, &b);
    until("open", || answering(&second));
    assert_eq!(fetch(&second), Answer::Ready { key });
    assert_eq!(folder(&b.store), before, "the block's files were moved");
    let origin = b.store.origin(&key).unwrap();
    assert!(origin.downloaded_only());
    assert!(origin.vouched[0].date_ms >= vouched);
    second.end_check(&[]);
}

// covers: B-33
#[test]
fn in_observe_nothing_is_published_and_a_difference_is_counted_reported_and_suspends() {
    let fake = FakeBuild::start();
    fake.set_mode(blocks::Mode::Observe);
    let other = machine();
    let (key, step) = block(&other.store, 51, 20_000, None);
    let theirs = super::pack::pack_block(&other.store, &key, &other.session).unwrap();
    fake.put_block(
        address(&key),
        "person/9",
        &theirs.pack.bytes().unwrap(),
        theirs.outputs,
        1000,
        blocks::Class::Library,
    );
    // It writes nowhere: what is under test is the comparison, not an upload.
    fake.set_scopes(None, &["person/1", "person/9"]);
    // The manifest names the block: a prefetch would download it once before the comparison
    // downloads it again.
    fake.set_manifest(vec![Pair(address(&step), address(&key))]);
    // This machine built the same key with other bytes.
    let m = machine();
    let (key_here, _) = {
        let k = block(&m.store, 52, 20_000, Some(me(&fake)));
        // Move it under the other machine's key: same key, other outputs.
        let b = m.store.block(&k.0).unwrap().unwrap();
        let src = m.store.root().with_file_name("mine.rlib");
        std::fs::copy(&b.files[0].path, &src).unwrap();
        m.store
            .publish_with_origin(
                &key,
                &json!({"step": step}),
                &[NewFile {
                    name: "liba.rlib".into(),
                    source: src,
                }],
                &Origin::built_here("1-1", Some(me(&fake))),
                SystemTime::now(),
            )
            .unwrap();
        k
    };
    let _ = key_here;
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    // A wrapper never waits for a download in observe, and asking for hints starts no prefetch.
    assert_eq!(ask(&relay, Request::Hints { step }), Answer::None);
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::None);
    ask(&relay, built(key, step));
    until("compared", || relay.state().tally.compared == 1);
    until("reported", || !fake.reports().is_empty());
    let tally = relay.state().tally.clone();
    assert_eq!((tally.compared_others, tally.compared_differed), (1, 1));
    let report = &fake.reports()[0];
    assert_eq!(
        (report.scope.as_str(), report.problem),
        ("person/9", blocks::Problem::Differs)
    );
    assert!(m.store.suspended_at(&step, SystemTime::now()).is_some());
    // No file in the store came from the pack.
    let here = m.store.block(&key).unwrap().unwrap();
    assert_ne!(*here.files[0].sha256.as_bytes(), theirs.outputs.0);
    // One download for one comparison.
    assert_eq!(fake.count(route::STORE_GET), 1);
    let lines = relay.end_check(&[]);
    assert!(
        lines.iter().any(|line| line
            == "build: sharing observed: 1 block compared with the shared store, 1 differed; it is reported and not reused here for 15 days"),
        "{lines:?}"
    );
    let closes = fake.closes();
    assert_eq!(closes.len(), 1);
    assert_eq!(
        (
            closes[0].counts.compared,
            closes[0].counts.compared_others,
            closes[0].counts.compared_differed
        ),
        (1, 1, 1)
    );
}

// covers: B-33
#[test]
fn observe_opens_what_it_compares_within_the_room_a_download_gets() {
    let fake = FakeBuild::start();
    fake.set_mode(blocks::Mode::Observe);
    fake.set_scopes(None, &["person/1", "person/9"]);
    // A block of 8 MiB of zeros, whose pack is a few KB: past 64 times its size.
    let other = machine();
    let key = Digest::of(b"zeros");
    let step = Digest::of(b"zeros-step");
    let src = other.store.root().with_file_name("zeros.rlib");
    std::fs::write(&src, vec![0u8; 8 << 20]).unwrap();
    other
        .store
        .publish_with_origin(
            &key,
            &json!({"step": step, "class": "library"}),
            &[NewFile {
                name: "liba.rlib".into(),
                source: src.clone(),
            }],
            &Origin::built_here("1-1", None),
            SystemTime::now(),
        )
        .unwrap();
    let theirs = super::pack::pack_block(&other.store, &key, &other.session).unwrap();
    let pack = theirs.pack.bytes().unwrap();
    assert!((pack.len() as u64) * blocks::pack::MOST_EXPANSION < 8 << 20);
    fake.put_block(
        address(&key),
        "person/9",
        &pack,
        theirs.outputs,
        1000,
        blocks::Class::Library,
    );
    // This machine built the same block.
    let m = machine();
    m.store
        .publish_with_origin(
            &key,
            &json!({"step": step, "class": "library"}),
            &[NewFile {
                name: "liba.rlib".into(),
                source: src,
            }],
            &Origin::built_here("1-1", Some(me(&fake))),
            SystemTime::now(),
        )
        .unwrap();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.runtime.block_on(relay.clone().compare(
        hushrun_build::model::Kind::Rustc,
        key,
        address(&key),
        false,
    ));
    // Downloaded, then refused before it was unpacked: nothing compared, nothing reported.
    assert_eq!(fake.count(route::STORE_GET), 1);
    assert_eq!(relay.state().tally.compared, 0);
    assert!(fake.reports().is_empty());
    relay.end_check(&[]);
}

// covers: B-30, B-34
#[test]
fn the_prefetch_takes_macros_scripts_and_libraries_and_leaves_programs_and_kept_keys() {
    let fake = FakeBuild::start();
    let a = machine();
    let classes = [
        blocks::Class::Library,
        blocks::Class::Program,
        blocks::Class::ProcMacro,
        blocks::Class::BuildScript,
        // A library whose first key this machine keeps to itself.
        blocks::Class::Library,
    ];
    let mut pairs = Vec::new();
    let mut made = Vec::new();
    for (i, class) in classes.into_iter().enumerate() {
        let (key, step) = block(&a.store, 150 + i as u8, 20_000, Some(me(&fake)));
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            address(&key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            5000,
            class,
        );
        pairs.push(Pair(address(&step), address(&key)));
        made.push((key, step));
    }
    fake.set_manifest(pairs);
    let b = machine();
    let now = SystemTime::now();
    b.store
        .keep_local(
            &made[4].1,
            "links otherwise here",
            now + Duration::from_secs(86_400),
            now,
        )
        .unwrap();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let _ = ask(&relay, Request::Hints { step: made[0].1 });
    let arrived = |i: usize| {
        relay
            .state()
            .fetches
            .get(&address(&made[i].0))
            .is_some_and(|f| matches!(f.state, super::Download::Arrived(_)))
    };
    until("prefetched", || arrived(0) && arrived(2) && arrived(3));
    let state = relay.state();
    assert!(
        !state.fetches.contains_key(&address(&made[1].0)),
        "a program waits to be asked for"
    );
    assert!(
        !state.fetches.contains_key(&address(&made[4].0)),
        "a key kept on this machine asks the shared store nothing"
    );
    drop(state);
    assert!(super::prefetched(blocks::Class::ProcMacro));
    assert!(super::prefetched(blocks::Class::BuildScript));
    assert!(super::prefetched(blocks::Class::Library));
    for class in [
        blocks::Class::Program,
        blocks::Class::Other,
        blocks::Class::Unknown,
    ] {
        assert!(!super::prefetched(class), "{class:?}");
    }
    relay.end_check(&[]);
}

// covers: B-30
#[test]
fn the_prefetch_queues_macros_and_scripts_before_libraries_each_in_the_manifests_order() {
    use blocks::Class::{BuildScript, Library, Other, ProcMacro, Program};
    // As a lookup answers the manifest: the order cargo would need them is not its order.
    let found = vec![
        (Library, 1),
        (Program, 2),
        (ProcMacro, 3),
        (Library, 4),
        (BuildScript, 5),
        (Other, 6),
        (ProcMacro, 7),
        (Library, 8),
    ];
    let order: Vec<u8> = super::prefetch_order(Kind::Rustc, found.clone(), |found| found.0, false)
        .into_iter()
        .map(|found| found.1)
        .collect();
    assert_eq!(order, [3, 5, 7, 1, 4, 8]);
    // B-63: a bake's relay takes the rest too, last.
    let whole: Vec<u8> = super::prefetch_order(Kind::Rustc, found.clone(), |found| found.0, true)
        .into_iter()
        .map(|found| found.1)
        .collect();
    assert_eq!(whole, [3, 5, 7, 1, 4, 8, 2, 6]);
    // B-81, B-175: a kind a build tool keys itself takes every block its manifest names, in
    // the manifest's order, a bake's relay or not: its blocks go up as `other`.
    for kind in [Kind::Gradle, Kind::Maven] {
        for whole in [false, true] {
            let order: Vec<u8> = super::prefetch_order(kind, found.clone(), |found| found.0, whole)
                .into_iter()
                .map(|found| found.1)
                .collect();
            assert_eq!(order, [1, 2, 3, 4, 5, 6, 7, 8], "{kind:?}");
        }
    }
}

// covers: B-29, B-34
#[test]
fn a_linked_output_the_trusted_copy_disagrees_with_stays_and_its_key_is_kept_here() {
    // `begin` refuses a library with `differs` and the trusted copy is served in its place. A
    // linked output is what this machine's linker makes: it stays, and its key is kept here.
    for class in [
        LocalClass::ProcMacro,
        LocalClass::BuildScript,
        LocalClass::Program,
    ] {
        let fake = FakeBuild::start();
        let m = machine();
        let (key, step) = block(&m.store, 9, 10_000, Some(me(&fake)));
        fake.force_begin(
            address(&key),
            json!({"answer":"refused","reason":"differs"}),
            1,
        );
        let relay = start(&fake, &m, |_| {});
        begin(&relay, &m);
        until("open", || answering(&relay));
        ask(
            &relay,
            Request::Built {
                key,
                step,
                class,
                portable: true,
                bound: false,
                cost_ms: 1000,
            },
        );
        until("refused", || {
            fake.count(route::BEGIN) >= 1 && waiting(&m).is_empty() && no_claims(&m)
        });
        let lines = relay.end_check(&[]);
        assert!(
            m.store.block(&key).unwrap().is_some(),
            "{class:?}: it stays"
        );
        assert!(m.store.kept_local(&step).is_some(), "{class:?}");
        assert_eq!(m.store.suspended(&step), None, "{class:?}");
        assert!(
            lines.iter().any(|l| l.contains("keeps its own")),
            "{class:?}: {lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("discarded")), "{lines:?}");
    }
}

/// A store holding `n` libraries of `size` bytes, each in the fake's object store too.
fn served(fake: &FakeBuild, n: u8, size: usize, cost_ms: u32) -> Vec<(Digest, Digest)> {
    let src = machine();
    (0..n)
        .map(|i| {
            let (key, step) = block(&src.store, 100 + i, size, None);
            let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
            fake.put_block(
                address(&key),
                "person/1",
                &packed.pack.bytes().unwrap(),
                packed.outputs,
                cost_ms,
                blocks::Class::Library,
            );
            (key, step)
        })
        .collect()
}

// covers: B-26
#[test]
fn on_a_slow_link_with_no_manifest_a_build_waits_for_every_download_and_reuses_it() {
    // ADR 0144: 1 Mbit/s for the whole link, crates of 300 ms that pack to 100 kB: a download
    // takes most of a second, longer than half a crate's compile. Each is waited for and
    // reused all the same, so what a build reuses never depends on its link or its load.
    const RATE: u64 = 125_000;
    const SIZE: usize = 100_000;
    let fake = FakeBuild::start();
    fake.throttle_store(RATE);
    let crates = served(&fake, 8, SIZE, 300);
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    for (key, step) in &crates {
        let answer = ask(
            &relay,
            Request::Fetch {
                step: *step,
                keys: vec![*key],
                class: LocalClass::Library,
                local_ms: Some(300),
            },
        );
        assert_eq!(answer, Answer::Ready { key: *key });
    }
    relay.end_check(&[]);
    assert_eq!(fake.count(route::STORE_GET), crates.len());
}

// covers: B-26
#[test]
fn a_download_is_waited_for_to_its_end_whatever_its_cost_says() {
    // ADR 0144: 500 kB at 250 kB/s takes two seconds, a thousand times the millisecond this
    // machine's own compile took, whatever the uploader says its compile took (a millisecond,
    // the most there is, or nothing): each is waited for to its end and reused, so whether a
    // block is reused never depends on how fast this machine or its link is.
    for cost_ms in [1, u32::MAX, 0] {
        let m = machine();
        let fake = FakeBuild::start();
        fake.throttle_store(250_000);
        let crates = served(&fake, 1, 500_000, cost_ms);
        let relay = start(&fake, &m, |_| {});
        begin(&relay, &m);
        until("open", || answering(&relay));
        let (key, step) = crates[0];
        let answer = ask(
            &relay,
            Request::Fetch {
                step,
                keys: vec![key],
                class: LocalClass::Library,
                local_ms: Some(1),
            },
        );
        assert_eq!(answer, Answer::Ready { key }, "cost {cost_ms}");
        relay.end_check(&[]);
    }
}

// covers: B-26
#[test]
fn three_failures_rest_the_relay_and_a_refusal_stops_it_for_the_run() {
    let fake = FakeBuild::start();
    let crates = served(&fake, 4, 10_000, 5000);
    fake.fail(route::STORE_GET, 500, 3);
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    for (key, step) in &crates[..3] {
        let _ = ask(
            &relay,
            Request::Fetch {
                step: *step,
                keys: vec![*key],
                class: LocalClass::Library,
                local_ms: None,
            },
        );
    }
    until("resting", || {
        matches!(relay.state().phase, super::Phase::Resting(_))
    });
    let (key, step) = crates[3];
    let started = Instant::now();
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::None);
    assert!(started.elapsed() < Duration::from_millis(200));
    relay.end_check(&[]);

    // A 401 in the middle of a run: nothing more is asked, markers stay, one line says so.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    fake.fail(route::BEGIN, 401, 10);
    let (key, step) = block(&m.store, 61, 5_000, Some(me(&fake)));
    ask(&relay, built(key, step));
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    let lines = relay.end_check(&[]);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("sharing stopped for this run")),
        "{lines:?}"
    );
    assert_eq!(waiting(&m).len(), 1);
}

// covers: B-34
#[test]
fn a_relay_says_sharing_stopped_only_when_a_decision_stopped_it() {
    // Sharing: yes, from `open` on its way too.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    assert_eq!(ask(&relay, Request::Sharing), Answer::Ok);
    until("open", || answering(&relay));
    assert_eq!(ask(&relay, Request::Sharing), Answer::Ok);
    relay.end_check(&[]);
    // `open` says the org doesn't share: a decision.
    let off = FakeBuild::start();
    off.set_sharing(false);
    let m = machine();
    let relay = start(&off, &m, |_| {});
    begin(&relay, &m);
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    assert_eq!(ask(&relay, Request::Sharing), Answer::None);
    relay.end_check(&[]);
    // The caller is refused: a decision.
    let refusing = FakeBuild::start();
    refusing.fail(route::OPEN, 403, 2);
    let m = machine();
    let relay = start(&refusing, &m, |_| {});
    begin(&relay, &m);
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    assert_eq!(ask(&relay, Request::Sharing), Answer::None);
    relay.end_check(&[]);
    // A server that can't be reached is none.
    let m = machine();
    let relay = start(&fake, &m, |c| {
        c.access.base = "http://127.0.0.1:9/o/acme".into();
        c.tuning.open = Duration::from_millis(300);
    });
    begin(&relay, &m);
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    assert_eq!(ask(&relay, Request::Sharing), Answer::Ok);
    relay.end_check(&[]);
}

// covers: B-34
#[test]
fn a_withdrawn_block_is_not_vouched_for_and_an_unreachable_server_is_offline() {
    let fake = FakeBuild::start();
    let crates = served(&fake, 1, 10_000, 1000);
    let (key, step) = crates[0];
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    assert_eq!(
        ask(
            &relay,
            Request::Fetch {
                step,
                keys: vec![key],
                class: LocalClass::Library,
                local_ms: None
            }
        ),
        Answer::Ready { key }
    );
    let outputs = b.store.origin(&key).unwrap().vouched[0].outputs;
    relay.end_check(&[]);
    fake.withdraw(address(&key));
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    assert_eq!(
        ask(&relay, Request::Vouch { key, step, outputs }),
        Answer::None
    );
    relay.end_check(&[]);
    // Unreachable: offline, so an entry of any age counts.
    let gone = FakeBuild::start();
    let m = machine();
    let relay = start(&gone, &m, |c| {
        c.access.base = "http://127.0.0.1:9/o/acme".into();
        c.tuning.open = Duration::from_millis(300);
    });
    begin(&relay, &m);
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    assert_eq!(
        ask(&relay, Request::Vouch { key, step, outputs }),
        Answer::Offline
    );
    let lines = relay.end_check(&[]);
    assert!(
        lines.iter().any(|l| l.contains("can't be reached")),
        "{lines:?}"
    );
}

// covers: B-26
#[test]
fn a_long_session_folder_gets_its_socket_in_a_private_folder_and_a_wrapper_reaches_it() {
    let fake = FakeBuild::start();
    let m = machine();
    let long = m.session.join("x".repeat(80));
    std::fs::create_dir_all(&long).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&long, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let relay = start(&fake, &m, |_| {});
    let share = relay.begin_check(&long, None, None, &|_| None).unwrap();
    assert!(!share.socket.starts_with(&long));
    assert!(share.socket.as_os_str().len() <= hushrun_build::relay::MOST_SOCKET_PATH);
    until("open", || answering(&relay));
    let step = Digest::of(b"none");
    let answer = hushrun_build::relay::ask(
        &share.socket,
        &Request::Hints { step },
        Duration::from_secs(5),
    );
    assert_eq!(answer, Some(Answer::None));
    relay.end_check(&[]);
    assert!(!Path::new(&share.socket).exists());
}

// covers: B-5, B-24, B-29
#[test]
fn a_block_that_may_not_leave_the_machine_gets_no_marker() {
    // What the wrapper says of a block built for target-cpu=native, or holding an unkeyed
    // value: not portable.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    let (key, step) = block(&m.store, 71, 5_000, Some(me(&fake)));
    let answer = ask(
        &relay,
        Request::Built {
            key,
            step,
            class: LocalClass::Library,
            portable: false,
            bound: false,
            cost_ms: 1000,
        },
    );
    assert_eq!(answer, Answer::Ok);
    relay.end_check(&[]);
    assert!(waiting(&m).is_empty());
    assert_eq!(fake.count(route::BEGIN), 0);
}

// covers: B-28, B-29
#[test]
fn a_pack_larger_than_memory_holds_goes_up_streamed_from_its_file() {
    let fake = FakeBuild::start();
    let m = machine();
    // 3 MB of bytes that don't compress, against 1 MiB held in memory: both passes spill.
    let (key, step) = block(&m.store, 81, 3_000_000, Some(me(&fake)));
    let relay = start(&fake, &m, |c| c.tuning.spill = 1 << 20);
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(&relay, built(key, step));
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    relay.end_check(&[]);
    let packed = super::pack::pack_block(&m.store, &key, &m.session).unwrap();
    assert!(packed.sealed.bytes > 1 << 20);
    assert_eq!(
        fake.object(address(&key)).unwrap(),
        packed.pack.bytes().unwrap()
    );
    // The spilled files went with the upload.
    let packs = m.store.root().join("outbox/tmp");
    let left: Vec<_> = walk(&packs);
    assert!(left.is_empty(), "{left:?}");
}

/// A library block in `store` of `size` bytes that no compressor shrinks, built here by `by`.
fn noise_block(store: &Store, seed: u8, size: usize, by: Option<Identity>) -> (Digest, Digest) {
    let key = Digest::of(&[seed, 1]);
    let step = Digest::of(&[seed, 2]);
    let dir = store.root().with_file_name(format!("src-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("liba.rlib");
    // xorshift64*: a byte stream with no repeat a compressor's window could find.
    let mut state = 0x9e37_79b9_7f4a_7c15u64 ^ u64::from(seed);
    let mut bytes = Vec::with_capacity(size + 8);
    while bytes.len() < size {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        bytes.extend_from_slice(&state.wrapping_mul(0x2545_f491_4f6c_dd1d).to_le_bytes());
    }
    bytes.truncate(size);
    std::fs::write(&file, &bytes).unwrap();
    let description = json!({"step": step, "class": "library", "repository": "github.com/acme/shop", "rustc_ms": 60000, "built_ms": 1});
    store
        .publish_with_origin(
            &key,
            &description,
            &[NewFile {
                name: "liba.rlib".into(),
                source: file,
            }],
            &Origin::built_here("1-1", by),
            SystemTime::now(),
        )
        .unwrap();
    (key, step)
}

// covers: B-28, B-29
#[test]
fn a_pack_over_64_mib_goes_up_from_its_file_and_another_machine_opens_it_byte_for_byte() {
    use super::pack::IN_MEMORY;
    let fake = FakeBuild::start();
    let a = machine();
    // 70 MiB that don't compress, with the relay's own limit: the pack is over 64 MiB.
    let (key, step) = noise_block(&a.store, 82, IN_MEMORY + (6 << 20), Some(me(&fake)));
    // `begin` answers a second late, so the packed block is seen where it waits for its PUT.
    fake.delay(route::BEGIN, Duration::from_secs(1));
    let relay = start(&fake, &a, |_| {});
    assert_eq!(relay.config.tuning.spill, IN_MEMORY);
    begin(&relay, &a);
    until("open", || answering(&relay));
    ask(&relay, built_costing(key, step, 60_000));
    let packs = a.store.root().join("outbox/tmp");
    until("a pack over 64 MiB in the run's folder", || {
        walk(&packs)
            .iter()
            .any(|f| f.metadata().is_ok_and(|m| m.len() > IN_MEMORY as u64))
    });
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || waiting(&a).is_empty() && no_claims(&a));
    relay.end_check(&[]);
    assert!(walk(&packs).is_empty(), "{:?}", walk(&packs));
    let object = fake.object(address(&key)).unwrap();
    assert!(object.len() > IN_MEMORY, "{}", object.len());
    assert_eq!(
        fake.block(address(&key)).unwrap().bytes,
        object.len() as u64
    );

    // Another machine downloads it, opens it with the key and puts it in its store: the same
    // bytes, recorded as a download.
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let answer = ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    assert_eq!(answer, Answer::Ready { key });
    let theirs = b.store.block(&key).unwrap().unwrap();
    let ours = a.store.block(&key).unwrap().unwrap();
    assert_eq!(theirs.files.len(), 1);
    assert_eq!(theirs.files[0].sha256, ours.files[0].sha256);
    assert!(
        std::fs::read(&theirs.files[0].path).unwrap()
            == std::fs::read(&ours.files[0].path).unwrap(),
        "the downloaded file differs"
    );
    assert!(b.store.origin(&key).unwrap().downloaded_only());
    // Reused as a download: the server vouches for it, with its outputs.
    let outputs = blocks::outputs_digest(
        &theirs
            .files
            .iter()
            .map(|f| blocks::OutputFile {
                name: &f.name,
                size: f.size,
                sha256: Hex32(*f.sha256.as_bytes()),
            })
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        ask(&relay, Request::Vouch { key, step, outputs }),
        Answer::Served
    );
    relay.end_check(&[]);
    // Nothing of the download is left in the run's folder.
    assert!(walk(&b.store.root().join("incoming")).is_empty());
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|e| {
            if e.path().is_dir() {
                walk(&e.path())
            } else {
                vec![e.path()]
            }
        })
        .collect()
}

// covers: B-26
#[cfg(unix)]
#[test]
fn open_names_the_platform_of_the_compiler_s_host() {
    let fake = FakeBuild::start();
    let m = machine();
    // A stand-in compiler whose host is not the one hushrun was built for.
    let rustc = m.session.join("rustc");
    std::fs::write(
        &rustc,
        "#!/bin/sh\nprintf 'rustc 1.94.0\\nhost: x86_64-unknown-linux-gnu\\n'\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&rustc, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let relay = start(&fake, &m, |c| {
        c.compiler = Some((rustc.clone().into_os_string(), m.session.clone()));
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.end_check(&[]);
    assert_eq!(fake.opens()[0].platform, "x86_64-unknown-linux-gnu");
    assert_eq!(fake.closes()[0].platform, "x86_64-unknown-linux-gnu");
    // Unaskable: the target hushrun was built for, as the config names it.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |c| {
        c.compiler = Some(("/home/dev/no-such-rustc".into(), m.session.clone()));
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.end_check(&[]);
    assert_eq!(fake.opens()[0].platform, "aarch64-apple-darwin");
}

// covers: B-26, B-31
#[test]
fn every_request_carries_the_workspace_s_commit_and_an_untrusted_job_says_why_once() {
    let fake = FakeBuild::start();
    fake.set_policy(|p| {
        p.untrusted = Some(blocks::Untrusted::Environment);
        p.writes = false;
        p.write = None;
    });
    let crates = served(&fake, 1, 10_000, 1000);
    let (key, step) = crates[0];
    let m = machine();
    let commit = "c".repeat(40);
    let relay = start(&fake, &m, |c| c.commit = Some(commit.clone()));
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(&relay, Request::Hints { step });
    ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    let lines = relay.end_check(&[]);
    let says: Vec<&String> = lines.iter().filter(|l| l.contains("writes none")).collect();
    assert_eq!(says.len(), 1, "{lines:?}");
    assert!(
        says[0].contains("it names a deployment environment"),
        "{lines:?}"
    );
    let mut routes = Vec::new();
    for seen in fake.seen() {
        if [
            route::OPEN,
            route::HINTS_LOOKUP,
            route::LOOKUP,
            route::CLOSE,
        ]
        .contains(&seen.route.as_str())
        {
            let body: serde_json::Value = serde_json::from_slice(&seen.body).unwrap();
            assert_eq!(body["commit"], commit, "{}", seen.route);
            routes.push(seen.route.clone());
        }
    }
    for route in [
        route::OPEN,
        route::HINTS_LOOKUP,
        route::LOOKUP,
        route::CLOSE,
    ] {
        assert!(
            routes.iter().any(|r| r == route),
            "no {route} in {routes:?}"
        );
    }
}

/// The `Hushrun-Ci` header of every build request the fake saw.
fn ci_marks(fake: &FakeBuild) -> Vec<(String, Option<String>)> {
    fake.seen()
        .into_iter()
        .filter(|s| s.path.contains("/v0/build/"))
        .map(|s| (s.route, s.ci))
        .collect()
}

// covers: B-31
#[test]
fn a_token_in_ci_says_so_on_every_build_request_reads_only_and_is_told_why_once() {
    // The server's answer to a person's or an agent's token that says it runs in CI.
    let fake = FakeBuild::start();
    fake.set_policy(|p| {
        p.untrusted = Some(blocks::Untrusted::Credential);
        p.writes = false;
        p.write = None;
    });
    let crates = served(&fake, 1, 10_000, 1000);
    let (key, step) = crates[0];
    let m = machine();
    let relay = start_at(
        m.store.clone(),
        access(&fake, FakeBuild::AGENT_TOKEN),
        |c| {
            c.caller = hushrun_build::share::Caller::Ci {
                id_token: false,
                agent_token: true,
            };
        },
    );
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(&relay, Request::Hints { step });
    ask(
        &relay,
        Request::Fetch {
            step,
            keys: vec![key],
            class: LocalClass::Library,
            local_ms: None,
        },
    );
    // What the job builds itself gets no marker: nothing of it could go up.
    let (own, own_step) = block(&m.store, 9, 2_000, Some(relay.by.clone()));
    assert_eq!(ask(&relay, built(own, own_step)), Answer::Ok);
    let lines = relay.end_check(&[]);
    assert!(waiting(&m).is_empty());
    assert!(fake.begins().is_empty());
    let says: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("a person's or an agent's token"))
        .collect();
    assert_eq!(says.len(), 1, "{lines:?}");
    assert!(
        says[0].contains("reads the repository's trusted blocks and writes none"),
        "{lines:?}"
    );
    let marks = ci_marks(&fake);
    for route in [
        route::OPEN,
        route::HINTS_LOOKUP,
        route::LOOKUP,
        route::CLOSE,
    ] {
        assert!(
            marks.iter().any(|(r, _)| r == route),
            "no {route}: {marks:?}"
        );
    }
    assert!(
        marks.iter().all(|(_, ci)| ci.as_deref() == Some("1")),
        "{marks:?}"
    );

    // Outside CI the same token says nothing of the kind, and neither does a job's ID token.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start_at(
        m.store.clone(),
        access(&fake, FakeBuild::AGENT_TOKEN),
        |c| {
            c.caller = hushrun_build::share::Caller::Agent {
                sandbox: true,
                signs: true,
            }
        },
    );
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(&relay, Request::Hints { step });
    relay.end_check(&[]);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.end_check(&[]);
    let marks = ci_marks(&fake);
    assert!(marks.len() >= 4, "{marks:?}");
    assert!(marks.iter().all(|(_, ci)| ci.is_none()), "{marks:?}");
}

fn with_id_token(fake: &FakeBuild) -> impl FnOnce(&mut Config) + '_ {
    move |c: &mut Config| {
        c.access.credential = Some(crate::results::BuildCredential::GithubOidc {
            url: fake.id_token_url(),
            request_token: FakeBuild::ID_TOKEN_REQUEST.into(),
            job: "job-one".into(),
        });
        c.access.agent = false;
        c.access.machine = None;
        c.caller = hushrun_build::share::Caller::Ci {
            id_token: true,
            agent_token: false,
        };
    }
}

/// B-48, B-49: a GitLab job's credential: the fake's token for job `job`, its claims changed by
/// `change`, and its job token.
fn with_gitlab_job<'a>(
    fake: &'a FakeBuild,
    job: i64,
    change: impl FnOnce(&mut serde_json::Value) + 'a,
) -> impl FnOnce(&mut Config) + 'a {
    move |c: &mut Config| {
        let url = fake.url();
        let text = fake.gitlab_token_with(job, |claims| {
            claims["aud"] = serde_json::Value::from(url);
            change(claims);
        });
        let job = match crate::gitlab_job::read(
            &|name| match name {
                crate::gitlab_job::VARIABLE => Some(text.clone().into()),
                crate::gitlab_job::JOB_TOKEN => Some("glcbt-a-job-token".into()),
                _ => None,
            },
            &fake.url(),
            SystemTime::now(),
        ) {
            crate::gitlab_job::Token::Usable(job) => job,
            other => panic!("{other:?}"),
        };
        c.access.credential = Some(crate::results::BuildCredential::Gitlab(
            crate::results::GitlabCi::Usable {
                job,
                looked_up: true,
            },
        ));
        c.access.agent = false;
        c.access.machine = None;
        c.caller = hushrun_build::share::Caller::Ci {
            id_token: true,
            agent_token: false,
        };
    }
}

/// The one line an untrusted job's `open` says, for a policy whose reason is `Event`.
fn event_line(fake: &FakeBuild, change: impl FnOnce(&mut Config)) -> String {
    fake.set_policy(|p| {
        p.untrusted = Some(blocks::Untrusted::Event);
        p.writes = false;
        p.write = None;
    });
    let m = machine();
    let relay = start(fake, &m, change);
    begin(&relay, &m);
    until("open", || answering(&relay));
    let lines = relay.end_check(&[]);
    let says: Vec<&String> = lines.iter().filter(|l| l.contains("writes none")).collect();
    assert_eq!(says.len(), 1, "{lines:?}");
    says[0].clone()
}

// covers: B-31
#[test]
fn a_github_job_whose_event_isnt_trusted_is_told_so_in_github_s_words() {
    let fake = FakeBuild::start();
    assert_eq!(
        event_line(&fake, with_id_token(&fake)),
        "build: this job reads the repository's trusted blocks and writes none: \
         its event isn't a push or a schedule, nor a dispatch the repository allows"
    );
}

// covers: B-48
#[test]
fn a_gitlab_job_whose_pipeline_isnt_trusted_is_told_what_gitlab_com_trusts() {
    // On gitlab.com a listed branch trusts a push, and a schedule, web or API pipeline only where
    // the project's admin chose Trust pipelines started by a person: a scheduled pipeline told
    // "isn't a push or a schedule" would be told the wrong thing.
    let fake = FakeBuild::start();
    assert_eq!(
        event_line(&fake, with_gitlab_job(&fake, 41, |_| {})),
        "build: this job reads the repository's trusted blocks and writes none: \
         its pipeline isn't a push, nor a schedule, web or API run the project trusts \
         (Trust pipelines started by a person)"
    );
}

// covers: B-49
#[test]
fn a_gitlab_job_signs_every_request_and_begins_no_upload_it_cant_finish_before_its_token_ends() {
    let fake = FakeBuild::start();
    // A token with an hour left: open, begin, commit and close, each signed by the job's key.
    let m = machine();
    let relay = start(&fake, &m, with_gitlab_job(&fake, 31, |_| {}));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let (key, step) = block(&m.store, 7, 5_000, Some(relay.by.clone()));
    assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    until("stored", || {
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    let lines = relay.end_check(&[]);
    assert!(lines.is_empty(), "{lines:?}");
    let job = &fake.gitlab_jobs()[&31];
    assert!(!job.withdrawn);
    for route in [route::OPEN, route::BEGIN, route::COMMIT, route::CLOSE] {
        assert_eq!(job.signed.get(route), Some(&1), "{route}: {job:?}");
    }
    // One with a minute and a half left: `open` and `close` go, no `begin`, and it says why once.
    let m = machine();
    let soon = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 90;
    let relay = start(
        &fake,
        &m,
        with_gitlab_job(&fake, 32, move |claims| {
            claims["exp"] = serde_json::Value::from(soon);
        }),
    );
    begin(&relay, &m);
    until("open", || answering(&relay));
    let begins = fake.begins().len();
    let (key, step) = block(&m.store, 8, 5_000, Some(relay.by.clone()));
    assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    let lines = relay.end_check(&[]);
    assert_eq!(fake.begins().len(), begins, "{lines:?}");
    assert_eq!(
        lines,
        [
            "build: no more uploads this run: the job's ID token expires in less than 2 minutes",
            "build: 1 block wasn't uploaded before the job's command ended",
        ],
    );
    assert_eq!(waiting(&m).len(), 1, "the block's marker waits, untouched");
    assert_eq!(fake.gitlab_jobs()[&32].signed.get(route::CLOSE), Some(&1));
}

fn bearers(fake: &FakeBuild) -> Vec<String> {
    fake.seen()
        .iter()
        .filter(|s| s.path.contains("/v0/build/"))
        .map(|s| s.authorization.clone().unwrap_or_default())
        .collect()
}

// covers: B-31
#[test]
fn in_ci_every_build_request_carries_the_job_s_id_token_and_it_is_minted_again_before_it_expires() {
    // A token that lives ten minutes serves every request.
    let fake = FakeBuild::start();
    fake.set_id_token_seconds(600);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let (key, step) = block(&m.store, 91, 5_000, None);
    ask(&relay, Request::Hints { step });
    let _ = key;
    relay.end_check(&[]);
    let tokens = fake.id_tokens();
    assert_eq!(tokens.len(), 1);
    let sent = bearers(&fake);
    assert!(sent.len() >= 3, "{sent:?}");
    assert!(
        sent.iter().all(|b| *b == format!("Bearer {}", tokens[0])),
        "{sent:?}"
    );
    // Its audience is the backend's URL.
    assert!(
        fake.audiences()[0].contains("127.0.0.1"),
        "{:?}",
        fake.audiences()
    );

    // One within a minute of expiring is renewed in the background, and the next request
    // carries the new one.
    let fake = FakeBuild::start();
    fake.set_id_token_seconds(30);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    ask(
        &relay,
        Request::Hints {
            step: Digest::of(b"s"),
        },
    );
    let first = format!("Bearer {}", fake.id_tokens()[0]);
    let mut n = 0u32;
    until("a request carries the renewed token", || {
        n += 1;
        ask(
            &relay,
            Request::Hints {
                step: Digest::of(&n.to_le_bytes()),
            },
        );
        bearers(&fake).last() != Some(&first)
    });
    relay.end_check(&[]);
    let sent = bearers(&fake);
    let tokens = fake.id_tokens();
    assert!(
        sent.iter()
            .all(|b| tokens.iter().any(|t| *b == format!("Bearer {t}"))),
        "{sent:?}"
    );
    assert_eq!(sent[0], format!("Bearer {}", tokens[0]));
    assert_eq!(sent[1], format!("Bearer {}", tokens[0]));
}

// covers: B-31
#[test]
fn a_401_gets_a_fresh_id_token_and_one_more_try() {
    let fake = FakeBuild::start();
    fake.set_id_token_seconds(600);
    fake.fail(route::OPEN, 401, 1);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    assert_eq!(fake.count(route::OPEN), 2);
    assert_eq!(fake.id_tokens().len(), 2);
    relay.end_check(&[]);
    // A person's token isn't minted: a 401 stops the run's sharing as before.
    let fake = FakeBuild::start();
    fake.fail(route::OPEN, 401, 1);
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("stopped", || {
        matches!(relay.state().phase, super::Phase::Stopped(_))
    });
    assert_eq!(fake.count(route::OPEN), 1);
    relay.end_check(&[]);
}

// covers: B-31
#[test]
fn a_caller_the_policy_lets_write_nothing_or_ci_without_an_id_token_uploads_nothing() {
    // An agent token the policy gives no scope to write, and an agent token in CI outside
    // GitHub Actions, which reads only though the policy says it writes.
    for (agent_writes, uploads) in [(false, true), (true, false)] {
        let fake = FakeBuild::start();
        if !agent_writes {
            fake.set_scopes(None, &["protected/acme/shop"]);
        }
        let m = machine();
        let relay = start(&fake, &m, |c| {
            c.access.credential = Some(crate::results::BuildCredential::Token(
                FakeBuild::AGENT_TOKEN.into(),
            ));
            c.access.agent = true;
            c.caller = if uploads {
                hushrun_build::share::Caller::Agent {
                    sandbox: false,
                    signs: true,
                }
            } else {
                hushrun_build::share::Caller::Ci {
                    id_token: false,
                    agent_token: true,
                }
            };
        });
        begin(&relay, &m);
        until("open", || answering(&relay));
        let (key, step) = block(&m.store, 7, 2_000, None);
        assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
        until("the upload loop ended", || !relay.state().uploading);
        relay.end_check(&[]);
        assert_eq!(
            fake.count(route::BEGIN),
            0,
            "writes {agent_writes}, uploads {uploads}"
        );
    }
}

// covers: B-2
#[test]
fn a_ci_job_waits_for_open_until_it_answers_and_never_holds_the_relay_meanwhile() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    assert_eq!(relay.wait_open(), super::Opened::Answering);
    relay.end_check(&[]);

    // ADR 0144: an `open` that answers late, past the five seconds a CI job used to give it, is
    // waited for, and the job shares: whether it does never depends on how fast it got there.
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_millis(1500));
    let m = machine();
    let relay = start(&fake, &m, |c| {
        with_id_token(&fake)(c);
        c.tuning.open = Duration::from_secs(5);
    });
    begin(&relay, &m);
    assert_eq!(relay.wait_open(), super::Opened::Answering);
    relay.end_check(&[]);

    // A server that says nothing for the whole silence, twice, can't be reached.
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_secs(10));
    let m = machine();
    let relay = start(&fake, &m, |c| {
        with_id_token(&fake)(c);
        c.tuning.open = Duration::from_millis(300);
    });
    begin(&relay, &m);
    assert!(matches!(relay.wait_open(), super::Opened::Stopped(_)));
    relay.end_check(&[]);

    let fake = FakeBuild::start();
    fake.set_sharing(false);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    assert_eq!(relay.wait_open(), super::Opened::Off);
    relay.end_check(&[]);
}

// covers: B-25
#[test]
fn an_org_whose_plan_sets_storage_by_contract_is_told_to_get_in_touch_once() {
    let fake = FakeBuild::start();
    fake.set_policy(|p| {
        p.sharing = false;
        p.reason = Some(blocks::OffReason::Contract);
    });
    let m = machine();
    // Also where `open` decides whether the org shares, which is otherwise silent.
    let relay = start(&fake, &m, |c| c.open_decides = true);
    begin(&relay, &m);
    assert_eq!(relay.wait_open(), super::Opened::Off);
    let lines = relay.end_check(&[]);
    let said: Vec<&String> = lines.iter().filter(|l| l.contains("contract")).collect();
    assert_eq!(said.len(), 1, "{lines:?}");
    assert_eq!(
        said[0],
        "build: sharing is off for this run: the org's plan sets its shared storage by contract, and none is set yet: get in touch with hushrun to set it"
    );
    assert!(!lines.iter().any(|l| l.contains("upgrade")), "{lines:?}");
}

fn built_costing(key: Digest, step: Digest, cost_ms: u64) -> Request {
    Request::Built {
        key,
        step,
        class: LocalClass::Library,
        portable: true,
        bound: false,
        cost_ms,
    }
}

fn job_identity(fake: &FakeBuild, relay: &Arc<Relay>) -> Identity {
    let _ = fake;
    relay.by.clone()
}

// covers: B-24, B-29
#[test]
fn a_block_bound_to_folders_goes_up_from_a_ci_job_and_from_no_person() {
    // Bound: not portable only because it holds folders whose values its keys hold. Every job
    // of a repository has the same paths, and they name nobody; a person's hold a user name.
    let bound = |key, step| Request::Built {
        key,
        step,
        class: LocalClass::Program,
        portable: false,
        bound: true,
        cost_ms: 1000,
    };
    // A person's run: no marker.
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = block(&m.store, 71, 5_000, Some(me(&fake)));
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    assert_eq!(ask(&relay, bound(key, step)), Answer::Ok);
    relay.end_check(&[]);
    assert!(waiting(&m).is_empty());
    assert_eq!(fake.count(route::BEGIN), 0);
    // A CI job: it goes up.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let by = job_identity(&fake, &relay);
    let (key, step) = block(&m.store, 72, 5_000, Some(by));
    assert_eq!(ask(&relay, bound(key, step)), Answer::Ok);
    relay.end_check(&[]);
    assert_eq!(fake.count(route::COMMIT), 1, "it went up");
    // A run taken for a CI job by anything but its credential (the environment says CI on a
    // laptop, a token pasted into a job): its credential is a token, no job's ID token, so its
    // bound block, which holds that machine's folders, is not offered. What it built that is
    // portable still goes up.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |c| {
        c.caller = hushrun_build::share::Caller::Ci {
            id_token: true,
            agent_token: false,
        };
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    let by = job_identity(&fake, &relay);
    let (key, step) = block(&m.store, 75, 5_000, Some(by.clone()));
    assert_eq!(ask(&relay, bound(key, step)), Answer::Ok);
    relay.end_check(&[]);
    assert!(waiting(&m).is_empty(), "a bound block is not offered");
    assert_eq!(fake.count(route::BEGIN), 0);
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |c| {
        c.caller = hushrun_build::share::Caller::Ci {
            id_token: true,
            agent_token: false,
        };
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    let by = job_identity(&fake, &relay);
    let (key, step) = block(&m.store, 76, 5_000, Some(by));
    assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    relay.end_check(&[]);
    assert_eq!(fake.count(route::COMMIT), 1, "a portable one went up");
    // Neither portable nor bound: it stays, in CI too.
    let fake2 = FakeBuild::start();
    let m2 = machine();
    let relay2 = start(&fake2, &m2, with_id_token(&fake2));
    begin(&relay2, &m2);
    until("open", || answering(&relay2));
    let (key, step) = block(&m2.store, 74, 5_000, Some(job_identity(&fake2, &relay2)));
    assert_eq!(
        ask(
            &relay2,
            Request::Built {
                key,
                step,
                class: LocalClass::Program,
                portable: false,
                bound: false,
                cost_ms: 1000,
            }
        ),
        Answer::Ok
    );
    relay2.end_check(&[]);
    assert_eq!(fake2.count(route::BEGIN), 0);
}

// covers: B-31
#[test]
fn a_ci_job_s_end_sends_everything_it_built_however_long_the_store_takes() {
    // What the job built just before its command ended still goes up: its store goes with it.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let by = job_identity(&fake, &relay);
    let (key, step) = block(&m.store, 61, 5_000, Some(by.clone()));
    assert_eq!(ask(&relay, built_costing(key, step, 40_000)), Answer::Ok);
    let lines = relay.end_check(&[]);
    assert!(
        fake.block(address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored),
        "{lines:?}"
    );
    assert!(waiting(&m).is_empty(), "{lines:?}");

    // ADR 0144: a slow store, whatever the job writes (a pull request's `ci/…`, an untrusted
    // event's, the repository's trusted `protected/…`) and whatever the block's compile cost:
    // the end waits for the store's answer, the block is stored, and nothing waits after.
    for (write, untrusted) in [
        ("ci/1/pr7", false),
        ("ci/1/pr7", true),
        ("protected/1", false),
    ] {
        let fake = FakeBuild::start();
        fake.set_scopes(Some(write), &[write, "protected/1"]);
        if untrusted {
            fake.set_policy(|p| p.untrusted = Some(blocks::Untrusted::Event));
        }
        fake.delay(route::STORE_PUT, Duration::from_millis(1500));
        let m = machine();
        let relay = start(&fake, &m, with_id_token(&fake));
        begin(&relay, &m);
        until("open", || answering(&relay));
        let by = job_identity(&fake, &relay);
        let (key, step) = block(&m.store, 62, 5_000, Some(by));
        assert_eq!(ask(&relay, built_costing(key, step, 4)), Answer::Ok);
        until("its PUT started", || fake.count(route::STORE_PUT) > 0);
        let lines = relay.end_check(&[]);
        assert!(
            fake.block(address(&key))
                .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored),
            "{write} {untrusted}: {lines:?}"
        );
        assert!(
            waiting(&m).is_empty() && no_claims(&m),
            "{write}: {lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("uploaded before")),
            "{write}: {lines:?}"
        );
    }
}

/// A block only downloaded into `m`'s store, vouched for two days ago, whose compile took
/// `cost_ms`.
fn stale_download(fake: &FakeBuild, m: &Machine, cost_ms: u64) -> (Digest, Digest) {
    let (key, step) = (Digest::of(b"stale"), Digest::of(b"stale step"));
    let src = m.store.root().with_file_name("stale");
    std::fs::write(&src, b"bytes").unwrap();
    m.store
        .publish_with_origin(
            &key,
            &json!({"step": step, "class": "library", "rustc_ms": cost_ms}),
            &[NewFile {
                name: "liba.rlib".into(),
                source: src,
            }],
            &Origin::downloaded(Vouch {
                host: fake.origin(),
                org: "acme".into(),
                repository: "github.com/acme/shop".into(),
                scope: "person/2".into(),
                outputs: Hex32([1; 32]),
                date_ms: 0,
                word: hushrun_build::origin::Word::Served,
            }),
            SystemTime::now(),
        )
        .unwrap();
    (key, step)
}

// covers: B-26, B-34
#[test]
fn a_stale_vouch_counts_as_unreachable_only_when_open_failed() {
    // ADR 0144: `open` answers late, long past half of the block's 400 ms compile: the question
    // waits for it, then for its own lookup, which the server answers. It knows nothing of the
    // block: a "no", never "can't be reached".
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_millis(1500));
    let m = machine();
    let (key, step) = stale_download(&fake, &m, 400);
    let relay = start(&fake, &m, |c| c.tuning.open = Duration::from_secs(5));
    begin(&relay, &m);
    let vouch = Request::Vouch {
        key,
        step,
        outputs: Hex32([1; 32]),
    };
    assert_eq!(ask(&relay, vouch.clone()), Answer::None);
    assert!(fake.count(route::LOOKUP) >= 1);
    relay.end_check(&[]);

    // An `open` that fails, its server silent twice over: the server can't be reached, for it.
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_secs(10));
    let m = machine();
    let (key, step) = stale_download(&fake, &m, 400);
    let relay = start(&fake, &m, |c| c.tuning.open = Duration::from_millis(300));
    begin(&relay, &m);
    let answer = ask(
        &relay,
        Request::Vouch {
            key,
            step,
            outputs: Hex32([1; 32]),
        },
    );
    assert_eq!(answer, Answer::Offline);
    assert_eq!(fake.count(route::LOOKUP), 0);
    relay.end_check(&[]);

    // Once `open` has answered, a lookup slower than the block's budget used to be is waited
    // for: the server's answer decides, never a reuse it didn't vouch for.
    let fake = FakeBuild::start();
    fake.delay(route::LOOKUP, Duration::from_millis(1500));
    let m = machine();
    let (key, step) = stale_download(&fake, &m, 400);
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    let answer = ask(
        &relay,
        Request::Vouch {
            key,
            step,
            outputs: Hex32([1; 32]),
        },
    );
    assert_eq!(answer, Answer::None);
    let address = Relay::address_in(hushrun_build::model::Kind::Rustc, &key);
    assert_eq!(relay.state().vouched.get(&address), Some(&None));
    relay.end_check(&[]);
}

/// Every vouch `store` holds for `key`, dated at the epoch: two days old and more.
fn age(store: &Store, key: &Digest) {
    store
        .update_origin(key, |origin| {
            let mut origin = origin?;
            for vouch in &mut origin.vouched {
                vouch.date_ms = 0;
            }
            Some(origin)
        })
        .unwrap();
}

// covers: B-34
#[test]
fn every_stale_vouch_is_asked_in_one_lookup_once_open_has_answered() {
    // Three libraries this machine downloaded, whose compiles took 4 seconds where they were
    // built; a day later, and one of them withdrawn.
    let fake = FakeBuild::start();
    let crates = served(&fake, 3, 10_000, 4_000);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    for (key, step) in &crates {
        let answer = ask(
            &relay,
            Request::Fetch {
                step: *step,
                keys: vec![*key],
                class: LocalClass::Library,
                local_ms: None,
            },
        );
        assert_eq!(answer, Answer::Ready { key: *key });
    }
    relay.end_check(&[]);
    for (key, _) in &crates {
        age(&b.store, key);
    }
    fake.withdraw(address(&crates[2].0));
    let lookups = fake.count(route::LOOKUP);
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    // The first question asks about all three; the others wait for that one answer.
    let started = Instant::now();
    for (n, (key, step)) in crates.iter().enumerate() {
        let outputs = b.store.origin(key).unwrap().vouched[0].outputs;
        let answer = ask(
            &relay,
            Request::Vouch {
                key: *key,
                step: *step,
                outputs,
            },
        );
        let expected = if n < 2 { Answer::Served } else { Answer::None };
        assert_eq!(answer, expected, "{n}");
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    relay.end_check(&[]);
    assert_eq!(fake.count(route::LOOKUP), lookups + 1);
    let asked: Vec<blocks::LookupRequest> = fake
        .seen()
        .iter()
        .filter(|s| s.route == route::LOOKUP)
        .map(|s| serde_json::from_slice(&s.body).unwrap())
        .collect();
    let last = asked.last().unwrap();
    assert!(!last.fetch);
    let mut named = last.addresses.clone();
    named.sort();
    let mut all: Vec<Hex32> = crates.iter().map(|(key, _)| address(key)).collect();
    all.sort();
    assert_eq!(named, all);
    // What was served is renewed, and asks nothing the next day; the "no" is kept, so the
    // withdrawn block is never reused as a download again, whatever the network does.
    let now = super::now_ms();
    for (key, _) in &crates[..2] {
        let origin = b.store.origin(key).unwrap();
        assert!(origin.fresh(&fake.origin(), "acme", "github.com/acme/shop", now));
    }
    let origin = b.store.origin(&crates[2].0).unwrap();
    assert_eq!(
        origin.standing(None, now),
        hushrun_build::origin::Standing::Withdrawn
    );
}

// covers: B-30
#[test]
fn a_warm_target_with_an_empty_store_downloads_nothing() {
    // The manifest's blocks are served and this store has none of them; cargo compiles nothing,
    // so no wrapper asks.
    let fake = FakeBuild::start();
    let pairs: Vec<Pair> = served(&fake, 5, 50_000, 1_000)
        .iter()
        .map(|(key, step)| Pair(address(step), address(key)))
        .collect();
    fake.set_manifest(pairs);
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    relay.end_check(&[]);
    assert_eq!(fake.count(route::LOOKUP), 0);
    assert_eq!(fake.count(route::HINTS_LOOKUP), 0);
    assert_eq!(fake.served_bytes(), 0);
}

/// The fake's ID token endpoint, as a route [`FakeBuild::delay`] and [`FakeBuild::fail`] take.
const ID_TOKEN: &str = "/id-token";

// covers: B-26, B-31
#[test]
fn a_slow_id_token_endpoint_holds_no_request_that_has_a_token_and_the_end_mints_none() {
    // Tokens that live 61 seconds, so that every request finds the one held within a minute of
    // its expiry, from an endpoint that answers a renewal only after 20 seconds.
    let fake = FakeBuild::start();
    fake.set_id_token_seconds(61);
    // The endpoint is slow from the start, before the check begins: `open`'s first mint is
    // waited for (ADR 0144), and its token comes with less than a minute left, so one renewal
    // starts at once and is as slow. The fake counts a token when the request comes, not when
    // it answers: slowed only once `open` had answered, a renewal that began earlier on a slow
    // machine was answered at once, and the requests below carried its token.
    fake.delay(ID_TOKEN, Duration::from_secs(10));
    let m = machine();
    let relay = start(&fake, &m, |c| {
        with_id_token(&fake)(c);
        c.tuning.open = Duration::from_secs(10);
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    // Each request carries the token held while a renewal runs: none waits for the endpoint.
    // Shown by what was sent, not by time: a request that waited for the renewal would carry
    // the second token, which the endpoint answers only 10 seconds on.
    for n in 0..4u8 {
        assert_eq!(
            ask(
                &relay,
                Request::Hints {
                    step: Digest::of(&[n])
                }
            ),
            Answer::None
        );
    }
    // The end mints nothing: `close` carries the token held. The one renewal is still on the
    // wire, and no other began.
    relay.end_check(&[]);
    assert_eq!(fake.count(route::CLOSE), 1);
    let tokens = fake.id_tokens();
    assert_eq!(tokens.len(), 2);
    let sent = bearers(&fake);
    assert!(sent.len() >= 6, "{sent:?}");
    assert!(
        sent.iter().all(|b| *b == format!("Bearer {}", tokens[0])),
        "{sent:?}"
    );

    // A renewal that fails leaves the token held in use until its real expiry.
    let fake = FakeBuild::start();
    fake.set_id_token_seconds(61);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    fake.fail(ID_TOKEN, 500, 1_000);
    for n in 0..3u8 {
        ask(
            &relay,
            Request::Hints {
                step: Digest::of(&[n]),
            },
        );
    }
    assert!(answering(&relay));
    let lines = relay.end_check(&[]);
    assert!(!lines.iter().any(|l| l.contains("stopped")), "{lines:?}");
    let tokens = fake.id_tokens();
    assert_eq!(tokens.len(), 1);
    let sent = bearers(&fake);
    assert!(sent.len() >= 5, "{sent:?}");
    assert!(
        sent.iter().all(|b| *b == format!("Bearer {}", tokens[0])),
        "{sent:?}"
    );

    // ADR 0144: with no token to send, a mint that answers late is waited for, however long
    // it takes, and `open` goes with its token: whether the job shares never depends on how
    // fast the endpoint answered.
    let fake = FakeBuild::start();
    fake.delay(ID_TOKEN, Duration::from_millis(1500));
    let m = machine();
    let relay = start(&fake, &m, |c| {
        with_id_token(&fake)(c);
        c.tuning.open = Duration::from_millis(500);
    });
    begin(&relay, &m);
    until("open", || answering(&relay));
    let lines = relay.end_check(&[]);
    assert!(
        !lines.iter().any(|l| l.contains("can't be reached")),
        "{lines:?}"
    );
}

// covers: B-29, B-31
#[test]
fn a_silent_begin_or_commit_puts_its_upload_off_and_the_end_still_closes() {
    // ADR 0144: a `begin`, then a `commit`, whose server says nothing for the request's whole
    // silence fails as any unreachable server does: the block waits with a date, never cut off,
    // and `close` goes. In CI and on a person's machine alike.
    for (stalled, ci) in [
        (route::BEGIN, true),
        (route::COMMIT, true),
        (route::BEGIN, false),
    ] {
        let fake = FakeBuild::start();
        fake.delay(stalled, Duration::from_secs(30));
        let m = machine();
        let relay = start(&fake, &m, |c| {
            if ci {
                with_id_token(&fake)(c);
            }
            c.tuning.lookup = Duration::from_millis(500);
        });
        begin(&relay, &m);
        until("open", || answering(&relay));
        let by = if ci {
            job_identity(&fake, &relay)
        } else {
            me(&fake)
        };
        let (key, step) = block(&m.store, 64, 5_000, Some(by));
        assert_eq!(ask(&relay, built_costing(key, step, 400_000)), Answer::Ok);
        until("the stalled request was sent", || fake.count(stalled) > 0);
        relay.end_check(&[]);
        assert_eq!(fake.count(route::CLOSE), 1, "{stalled}");
        assert!(no_claims(&m), "{stalled}");
        let left = waiting(&m);
        assert_eq!(left.len(), 1, "{stalled}");
        assert_eq!(left[0].cutoffs, 0, "{stalled}");
        assert!(
            left[0].not_before_ms > super::now_ms(),
            "{stalled}: put off with a date"
        );
    }
}

/// A cold machine whose prefetch of `crates` (their hints and their packs) has arrived.
fn prefetched(fake: &FakeBuild, crates: &[(Digest, Digest)], m: &Machine) -> Arc<Relay> {
    for (_, step) in crates {
        let hint = blocks::pack::seal_hint(step.as_bytes(), b"{\"a hint\":1}").unwrap();
        fake.seed_hint(address(step), &hint);
    }
    fake.set_manifest(
        crates
            .iter()
            .map(|(key, step)| Pair(address(step), address(key)))
            .collect(),
    );
    let relay = start(fake, m, |_| {});
    begin(&relay, m);
    until("open", || answering(&relay));
    // The first wrapper that misses starts the prefetch; the rest arrives before cargo asks.
    ask(
        &relay,
        Request::Hints {
            step: Digest::of(b"not in the manifest"),
        },
    );
    until("prefetched", || {
        let state = relay.state();
        crates.iter().all(|(key, _)| {
            state
                .fetches
                .get(&address(key))
                .is_some_and(|f| matches!(f.state, super::Download::Arrived(_)))
        })
    });
    relay
}

/// Eight wrappers starting together, each asking for its crate's hints and then its block, as
/// the wrapper does: what each got.
fn eight_wrappers(relay: &Arc<Relay>, crates: &[(Digest, Digest)]) -> Vec<(Answer, Answer)> {
    std::thread::scope(|scope| {
        let asked: Vec<_> = crates
            .iter()
            .map(|(key, step)| {
                let relay = relay.clone();
                scope.spawn(move || {
                    let hints = ask(&relay, Request::Hints { step: *step });
                    let fetched = ask(
                        &relay,
                        Request::Fetch {
                            step: *step,
                            keys: vec![*key],
                            class: LocalClass::Library,
                            // Small crates: 40 ms here, a budget of 20.
                            local_ms: Some(40),
                        },
                    );
                    (hints, fetched)
                })
            })
            .collect();
        asked.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

// covers: B-26, B-30
#[test]
fn a_slow_download_is_no_failure_and_a_rest_still_serves_what_arrived() {
    // Eight small crates the prefetch brought, and three more blocks outside the manifest.
    let fake = FakeBuild::start();
    let crates = served(&fake, 8, 5_000, 2_000);
    let stalled: Vec<(Digest, Digest)> = (0..3u8)
        .map(|i| {
            let src = machine();
            let (key, step) = block(&src.store, 200 + i, 2_000, None);
            let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
            fake.put_block(
                address(&key),
                "person/1",
                &packed.pack.bytes().unwrap(),
                packed.outputs,
                2_000,
                blocks::Class::Library,
            );
            (key, step)
        })
        .collect();
    let m = machine();
    let relay = prefetched(&fake, &crates, &m);
    // ADR 0144: the store answers slowly, past what these compiles took here: each fetch is
    // waited for and reused, and three slow answers are no failures.
    fake.delay(route::STORE_GET, Duration::from_millis(500));
    for (key, step) in &stalled {
        let answer = ask(
            &relay,
            Request::Fetch {
                step: *step,
                keys: vec![*key],
                class: LocalClass::Library,
                local_ms: Some(10),
            },
        );
        assert_eq!(answer, Answer::Ready { key: *key });
    }
    assert_eq!(fake.count(route::STORE_GET), crates.len() + stalled.len());
    assert!(answering(&relay), "three slow answers rested the relay");
    for (n, (hints, fetched)) in eight_wrappers(&relay, &crates).into_iter().enumerate() {
        assert_eq!(hints, Answer::Hints { count: 1 }, "{n}");
        assert_eq!(fetched, Answer::Ready { key: crates[n].0 }, "{n}");
    }
    relay.end_check(&[]);
    assert_eq!(fake.closes()[0].counts.unused_downloads, 0);

    // Three lookups that fail rest the relay: no new request goes, and what arrived still serves.
    let fake = FakeBuild::start();
    let crates = served(&fake, 8, 5_000, 2_000);
    let m = machine();
    let relay = prefetched(&fake, &crates, &m);
    fake.fail(route::LOOKUP, 500, 3);
    for n in 0..3u8 {
        ask(
            &relay,
            Request::Fetch {
                step: Digest::of(&[n, 9]),
                keys: vec![Digest::of(&[n, 8])],
                class: LocalClass::Library,
                local_ms: None,
            },
        );
    }
    assert!(matches!(relay.state().phase, super::Phase::Resting(_)));
    let lookups = fake.count(route::LOOKUP);
    let hint_lookups = fake.count(route::HINTS_LOOKUP);
    for (n, (hints, fetched)) in eight_wrappers(&relay, &crates).into_iter().enumerate() {
        assert_eq!(hints, Answer::Hints { count: 1 }, "{n}");
        assert_eq!(fetched, Answer::Ready { key: crates[n].0 }, "{n}");
    }
    // A key the run knows nothing of is a miss, and asks nothing.
    let unknown = Digest::of(b"unknown");
    assert_eq!(
        ask(
            &relay,
            Request::Fetch {
                step: unknown,
                keys: vec![unknown],
                class: LocalClass::Library,
                local_ms: None,
            },
        ),
        Answer::None
    );
    assert_eq!(ask(&relay, Request::Hints { step: unknown }), Answer::None);
    assert_eq!(fake.count(route::LOOKUP), lookups);
    assert_eq!(fake.count(route::HINTS_LOOKUP), hint_lookups);
    relay.end_check(&[]);
}

// covers: B-26, B-29
#[test]
fn a_backend_gone_mid_run_is_said_once_and_uploads_rest_as_downloads_do() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    // The backend goes away; the run then builds sixteen blocks that may go up, four to a
    // `begin`.
    fake.set_unreachable(true);
    for n in 0..16u8 {
        let (key, step) = block(&m.store, 120 + n, 2_000, Some(me(&fake)));
        assert_eq!(ask(&relay, built(key, step)), Answer::Ok);
    }
    until("resting", || {
        matches!(relay.state().phase, super::Phase::Resting(_))
    });
    let lines = relay.end_check(&[]);
    // Three `begin`s that got no answer rest the relay: no fourth goes.
    let begins = fake
        .dropped()
        .iter()
        .filter(|path| path.contains("/blocks/begin"))
        .count();
    assert_eq!(begins, 3, "{:?}", fake.dropped());
    let said: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("stopped answering"))
        .collect();
    assert_eq!(said.len(), 1, "{lines:?}");
    assert!(
        said[0].starts_with("build: the backend stopped answering mid-run ("),
        "{lines:?}"
    );
    // Nothing was lost: every block waits for the next run.
    assert_eq!(waiting(&m).len(), 16);
}

/// Set in the process [`a_lookup_of_stale_vouches_that_panics_holds_up_neither_questions_nor_the_end`]
/// starts to be the run whose lookup panics: the store, the session folder, the fake's URL and
/// origin, and the stale block's key and first key, one a line.
const PANICKING_VOUCHES: &str = "HUSHRUN_TEST_PANICKING_VOUCHES";

// covers: B-29, B-34
#[cfg(unix)]
#[test]
fn a_lookup_of_stale_vouches_that_panics_holds_up_neither_questions_nor_the_end() {
    if let Ok(world) = std::env::var(PANICKING_VOUCHES) {
        return panicking_vouches(&world);
    }
    let fake = FakeBuild::start();
    let m = machine();
    // A download whose compile took 4 seconds: a question about it may wait 2.
    let (key, step) = stale_download(&fake, &m, 4_000);
    let world = [
        m.store.root().display().to_string(),
        m.session.display().to_string(),
        fake.url(),
        fake.origin(),
        key.hex(),
        step.hex(),
    ]
    .join("\n");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "cmd::build_relay::tests::a_lookup_of_stale_vouches_that_panics_holds_up_neither_questions_nor_the_end",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(PANICKING_VOUCHES, world)
        // The panic hook runs before the unwinding that ends the lookup, so a question waits for
        // it. With CI's RUST_BACKTRACE=1 the hook symbolizes a backtrace of some 50 frames from
        // the test binary's debug info: 40 to 130 ms on a Mac here, 1.4 s on CI's macOS runner.
        // What is tested is the relay, not the symbolizer. The panic's message is still printed.
        .env("RUST_BACKTRACE", "0")
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    assert!(
        said.contains("the test's panic: a lookup of stale vouches"),
        "{said}"
    );
    // The question after the panic was asked of the server, and the end sent `close`.
    assert_eq!(fake.count(route::LOOKUP), 1, "{said}");
    assert_eq!(fake.count(route::CLOSE), 1, "{said}");
}

/// The run whose lookup of stale vouches panics as `open` answers, in a process of its own: a
/// wrapper's question about a stale download still gets a lookup of its own and its answer, and
/// the end of the command doesn't wait for the lookup that is gone.
#[cfg(unix)]
fn panicking_vouches(world: &str) {
    use std::sync::atomic::Ordering;
    let lines: Vec<&str> = world.lines().collect();
    let [store, session, base, host, key, step] = lines[..] else {
        panic!("{world}")
    };
    let store = Store::new(Path::new(store));
    let (key, step) = (
        Digest::from_hex(key).unwrap(),
        Digest::from_hex(step).unwrap(),
    );
    super::fault::VOUCHES.store(true, Ordering::Relaxed);
    let relay = start_at(store, access_at(base, host, FakeBuild::TOKEN), |c| {
        c.tuning.close = Duration::from_secs(3);
    });
    relay
        .begin_check(Path::new(session), None, None, &|_| None)
        .unwrap();
    until("open", || answering(&relay));
    until("the lookup's panic", || {
        super::fault::VOUCHES_PANICKED.load(Ordering::Relaxed)
    });
    let answer = ask(
        &relay,
        Request::Vouch {
            key,
            step,
            outputs: Hex32([1; 32]),
        },
    );
    // The server doesn't know it: a "no", from the question's own lookup, which the run
    // recorded (ADR 0144: no budget answers in its place).
    assert_eq!(answer, Answer::None);
    let address = Relay::address_in(hushrun_build::model::Kind::Rustc, &key);
    assert_eq!(relay.state().vouched.get(&address), Some(&None));
    assert!(answering(&relay));
    // The end doesn't wait for a lookup that is gone (it has no deadline: one that waited would
    // never return), and `close` is sent.
    relay.end_check(&[]);
}

/// A Go package archive's block in `store`, built here by `by`: kind `go/1`, its first key its
/// key.
fn go_block(store: &Store, seed: u8, by: Option<Identity>) -> Digest {
    let key = Digest::of(&[seed, 7]);
    let dir = store.root().with_file_name(format!("go-src-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("archive");
    let bytes: Vec<u8> = (0..30_000)
        .map(|i| Digest::of(&[seed, (i / 32) as u8]).as_bytes()[i % 32])
        .collect();
    std::fs::write(&file, &bytes).unwrap();
    let description = json!({"schema": "hushrun.go-block/v1", "kind": "go/1", "step": key,
        "class": "library", "action": "00", "rustc_ms": 1000, "built_ms": 1});
    store
        .publish_with_origin(
            &key,
            &description,
            &[NewFile {
                name: "archive".into(),
                source: file,
            }],
            &Origin::built_here("1-1", by),
            SystemTime::now(),
        )
        .unwrap();
    key
}

fn go_address(key: &Digest) -> Hex32 {
    blocks::address("go/1", key.as_bytes())
}

/// A Go archive's line in a run's log.
fn go_entry(key: Digest, outcome: hushrun_build::model::Outcome) -> hushrun_build::session::Entry {
    hushrun_build::session::Entry {
        outcome,
        class: Some(LocalClass::Library),
        crate_name: String::new(),
        package: String::new(),
        rustc_ms: 0,
        saved_ms: 0,
        stored_bytes: 0,
        found: false,
        differed: false,
        note: None,
        portable: None,
        step: Some(key),
        key: Some(key),
        downloaded: false,
        baked: false,
        go: Some(hushrun_build::session::GoEntry::default()),
        xcode: None,
        cc: None,
        gradle: None,
        maven: None,
        tsc: None,
    }
}

// covers: B-24, B-30
// A check's close names only the crates that went up or could: one that may not leave the
// machine (here an `extern` keeps it, as nu-command in nushell) never goes up, and named it would
// be a block no bake or fetch can have, every image of the check partial. A block bound to
// folders goes up only from a CI job's own ID token, so a person's close leaves it out too.
#[test]
fn a_close_names_no_crate_that_stays_on_the_machine() {
    use hushrun_build::portable::{Portability, Reason};
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    relay
        .begin_check(&m.session, None, None, &|_| None)
        .unwrap();
    until("open", || answering(&relay));
    let with = |name: &[u8], reasons: &[Reason]| {
        let key = Digest::of(name);
        hushrun_build::session::Entry {
            go: None,
            class: Some(LocalClass::Library),
            portable: Some(Portability {
                portable: reasons.is_empty(),
                reasons: reasons.to_vec(),
                ..Portability::default()
            }),
            ..go_entry(key, hushrun_build::model::Outcome::BuiltAndStored)
        }
    };
    let travels = with(b"travels", &[]);
    let extern_ = with(b"extern", &[Reason::CargoHomeInOutput, Reason::Extern]);
    let bound = with(b"bound", &[Reason::CargoHomeInOutput]);
    relay.end_check(&[travels.clone(), extern_, bound]);
    let closes = fake.closes();
    let rust = closes
        .iter()
        .find(|c| c.kind == "rustc/1")
        .expect("a close");
    let key = travels.key.unwrap();
    assert_eq!(rust.manifest, vec![Pair(address(&key), address(&key))]);
}

// covers: B-45
#[test]
fn a_go_fetch_asks_the_server_only_about_what_the_checks_go_manifest_names() {
    let fake = FakeBuild::start();
    let a = machine();
    let named = go_block(&a.store, 71, Some(me(&fake)));
    let other = go_block(&a.store, 72, Some(me(&fake)));
    for key in [named, other] {
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            go_address(&key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Library,
        );
    }
    fake.set_manifest(vec![Pair(go_address(&named), go_address(&named))]);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    relay
        .begin_check(&b.session, None, Some("darwin_arm64".into()), &|_| None)
        .unwrap();
    until("the Go manifest", || {
        matches!(relay.state().go_manifest, super::GoManifest::Got(_))
    });
    let open = fake.opens().into_iter().find(|o| o.kind == "go/1").unwrap();
    assert_eq!(open.platform, "darwin_arm64");
    let lookups = fake.count(route::LOOKUP);
    // Most of what Go asks for no server holds: one the manifest doesn't name asks nothing.
    assert_eq!(
        ask(
            &relay,
            Request::GoFetch {
                key: other,
                local_ms: Some(60_000)
            }
        ),
        Answer::None
    );
    assert_eq!(
        ask(
            &relay,
            Request::GoFetch {
                key: named,
                local_ms: Some(60_000)
            }
        ),
        Answer::Ready { key: named }
    );
    // The prefetch's one lookup, and nothing for `other`.
    assert_eq!(fake.count(route::LOOKUP) - lookups, 1);
    let block = b.store.block(&named).unwrap().unwrap();
    assert_eq!(
        hushrun_build::model::Kind::of_description(&block.description),
        hushrun_build::model::Kind::Go
    );
    assert!(b.store.origin(&named).unwrap().downloaded_only());
    relay.end_check(&[]);
}

// covers: B-45
#[test]
fn a_go_fetch_that_comes_before_the_opens_answer_waits_for_them() {
    // \[ADR 0111\] Go asks for its first packages as COMMAND starts, while the check's `open`s
    // are still on the wire: a slow server used to make those packages compile whatever the
    // manifest named. Both `open`s answer two seconds late; the fetch, asked at once, still gets
    // its block.
    let fake = FakeBuild::start();
    let a = machine();
    let named = go_block(&a.store, 74, Some(me(&fake)));
    let packed = super::pack::pack_block(&a.store, &named, &a.session).unwrap();
    fake.put_block(
        go_address(&named),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::Library,
    );
    fake.set_manifest(vec![Pair(go_address(&named), go_address(&named))]);
    fake.delay(route::OPEN, Duration::from_secs(2));
    let b = machine();
    let relay = start(&fake, &b, |c| c.tuning.open = Duration::from_secs(10));
    relay
        .begin_check(&b.session, None, Some("linux_amd64".into()), &|_| None)
        .unwrap();
    assert!(
        matches!(relay.state().phase, super::Phase::Opening)
            || matches!(relay.state().go_manifest, super::GoManifest::Asking),
        "the opens answered before the fetch was asked: the test proves nothing"
    );
    assert_eq!(
        ask(
            &relay,
            Request::GoFetch {
                key: named,
                local_ms: None
            }
        ),
        Answer::Ready { key: named }
    );
    relay.end_check(&[]);

    // ADR 0144: whatever this machine's own compile of the key took (100 ms here), the fetch
    // waits for the `open` still on the wire, and for the manifest's prefetch, and reuses.
    let fake = FakeBuild::start();
    fake.put_block(
        go_address(&named),
        "person/1",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::Library,
    );
    fake.set_manifest(vec![Pair(go_address(&named), go_address(&named))]);
    fake.delay(route::OPEN, Duration::from_millis(1500));
    let c = machine();
    let relay = start(&fake, &c, |c| c.tuning.open = Duration::from_secs(10));
    relay
        .begin_check(&c.session, None, Some("linux_amd64".into()), &|_| None)
        .unwrap();
    assert_eq!(
        ask(
            &relay,
            Request::GoFetch {
                key: named,
                local_ms: Some(100)
            }
        ),
        Answer::Ready { key: named }
    );
    relay.end_check(&[]);
}

// covers: B-45
#[test]
fn a_go_block_built_here_goes_up_and_closes_as_go_1() {
    let fake = FakeBuild::start();
    let m = machine();
    let key = go_block(&m.store, 73, Some(me(&fake)));
    let relay = start(&fake, &m, |_| {});
    relay
        .begin_check(&m.session, None, Some("linux_amd64".into()), &|_| None)
        .unwrap();
    until("open", || answering(&relay));
    ask(&relay, Request::GoBuilt { key, cost_ms: 1000 });
    until("stored", || {
        fake.block(go_address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || no_claims(&m));
    let rust_key = Digest::of(b"a crate");
    let entries = vec![
        go_entry(key, hushrun_build::model::Outcome::BuiltAndStored),
        hushrun_build::session::Entry {
            go: None,
            step: Some(rust_key),
            ..go_entry(rust_key, hushrun_build::model::Outcome::BuiltAndStored)
        },
    ];
    relay.end_check(&entries);
    let begun = fake.begins();
    assert!(!begun.is_empty() && begun.iter().all(|b| b.kind == "go/1"));
    assert_eq!(begun[0].blocks[0].address, go_address(&key));
    assert_eq!(begun[0].blocks[0].hint_address, Some(go_address(&key)));
    let closes = fake.closes();
    let go = closes
        .iter()
        .find(|c| c.kind == "go/1")
        .expect("a Go close");
    let rust = closes
        .iter()
        .find(|c| c.kind == "rustc/1")
        .expect("a rustc close");
    assert_ne!(go.run, rust.run);
    assert_eq!(go.platform, "linux_amd64");
    assert_eq!(go.manifest, vec![Pair(go_address(&key), go_address(&key))]);
    assert_eq!(
        rust.manifest,
        vec![Pair(address(&rust_key), address(&rust_key))]
    );
}

// covers: B-45
#[test]
fn the_go_open_goes_beside_the_checks_own_and_waits_for_nothing() {
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_millis(1000));
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    let started = Instant::now();
    relay
        .begin_check(&m.session, None, Some("darwin_arm64".into()), &|_| None)
        .unwrap();
    until("the Go manifest", || {
        matches!(relay.state().go_manifest, super::GoManifest::Got(_))
    });
    // One `open`'s delay, not two in a row.
    assert!(
        started.elapsed() < Duration::from_millis(1800),
        "{:?}",
        started.elapsed()
    );
    relay.end_check(&[]);
}

// covers: B-45
#[test]
fn the_go_manifest_names_only_archives_that_may_leave() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    relay
        .begin_check(&m.session, None, Some("linux_amd64".into()), &|_| None)
        .unwrap();
    until("open", || answering(&relay));
    let shared = Digest::of(b"shared");
    let native = Digest::of(b"cgo");
    let kept = hushrun_build::session::Entry {
        go: Some(hushrun_build::session::GoEntry {
            go_cache: false,
            local: Some(hushrun_build::go::archive::Local::Native),
        }),
        ..go_entry(
            native,
            hushrun_build::model::Outcome::BuiltNotStored(
                hushrun_build::model::NotStored::StoreSkipped,
            ),
        )
    };
    relay.end_check(&[
        go_entry(shared, hushrun_build::model::Outcome::BuiltAndStored),
        kept,
    ]);
    let close = fake
        .closes()
        .into_iter()
        .find(|c| c.kind == "go/1")
        .expect("a Go close");
    assert_eq!(
        close.manifest,
        vec![Pair(go_address(&shared), go_address(&shared))]
    );
    // It was built, and counts so.
    assert_eq!(close.counts.built, 2);
}

/// A C or C++ object's block in `store`, built here by `by`, with a hint for its first key:
/// kind `cc/1`. Its key and first key.
fn cc_block(store: &Store, seed: u8, by: Option<Identity>) -> (Digest, Digest) {
    let key = Digest::of(&[seed, 8]);
    let step = Digest::of(&[seed, 9]);
    let dir = store.root().with_file_name(format!("cc-src-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("object");
    let bytes: Vec<u8> = (0..20_000)
        .map(|i| Digest::of(&[seed, (i / 32) as u8]).as_bytes()[i % 32])
        .collect();
    std::fs::write(&file, &bytes).unwrap();
    let description = json!({"schema": "hushrun.cc-block/v1", "kind": "cc/1", "step": step,
        "source": "{root}/a.c", "compile_ms": 1000, "place": "anywhere", "local": [],
        "platform": "x86_64-linux-gnu", "repository": null});
    store
        .publish_with_origin(
            &key,
            &description,
            &[NewFile {
                name: "object".into(),
                source: file,
            }],
            &Origin::built_here("1-1", by),
            SystemTime::now(),
        )
        .unwrap();
    store
        .add_hint(&step, format!("hint {seed}").as_bytes(), SystemTime::now())
        .unwrap();
    (key, step)
}

fn cc_address(key: &Digest) -> Hex32 {
    blocks::address("cc/1", key.as_bytes())
}

/// A C or C++ object's line in a run's log, compiled for `platform`.
fn cc_entry(
    key: Digest,
    step: Digest,
    platform: &str,
    outcome: hushrun_build::model::Outcome,
) -> hushrun_build::session::Entry {
    hushrun_build::session::Entry {
        go: None,
        step: Some(step),
        xcode: None,
        cc: Some(hushrun_build::cc::launcher::CcEntry {
            platform: platform.into(),
            ..Default::default()
        }),
        ..go_entry(key, outcome)
    }
}

const LINUX: &str = "x86_64-linux-gnu";

// covers: B-60
#[test]
fn a_cc_question_asks_the_server_only_about_what_the_checks_cc_manifest_names() {
    let fake = FakeBuild::start();
    let a = machine();
    let (named, named_step) = cc_block(&a.store, 81, Some(me(&fake)));
    let (other, other_step) = cc_block(&a.store, 82, Some(me(&fake)));
    for (key, step) in [(named, named_step), (other, other_step)] {
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            cc_address(&key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Library,
        );
        let hint = blocks::pack::seal_hint(step.as_bytes(), &a.store.hints(&step)[0]).unwrap();
        fake.seed_hint(cc_address(&step), &hint);
    }
    fake.set_manifest(vec![Pair(cc_address(&named_step), cc_address(&named))]);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    // No `cc/1` open until a compile asks: only it knows the target.
    assert!(fake.opens().iter().all(|o| o.kind != "cc/1"));
    let hints = |step| Request::CcHints {
        step,
        platform: LINUX.into(),
        local_ms: Some(60_000),
    };
    let fetch = |step, key| Request::CcFetch {
        step,
        keys: vec![key],
        platform: LINUX.into(),
        local_ms: Some(60_000),
    };
    let (lookups, hint_lookups) = (fake.count(route::LOOKUP), fake.count(route::HINTS_LOOKUP));
    // A first key the manifest doesn't name asks nothing, hints or blocks.
    assert_eq!(ask(&relay, hints(other_step)), Answer::None);
    assert_eq!(ask(&relay, fetch(other_step, other)), Answer::None);
    assert_eq!(fake.count(route::LOOKUP), lookups);
    assert_eq!(fake.count(route::HINTS_LOOKUP), hint_lookups);
    let open = fake.opens().into_iter().find(|o| o.kind == "cc/1").unwrap();
    assert_eq!(open.platform, LINUX);
    // Nor does a platform no compile of the check asked about, beyond its own `open`.
    assert_eq!(
        ask(
            &relay,
            Request::CcHints {
                step: named_step,
                platform: "Not A Triple".into(),
                local_ms: None,
            }
        ),
        Answer::None
    );
    // One it names: the prefetch's one lookup of hints and one of blocks.
    assert_eq!(ask(&relay, hints(named_step)), Answer::Hints { count: 1 });
    assert_eq!(b.store.shared_hints(&named_step), vec![b"hint 81".to_vec()]);
    // A key a hint leads to that the manifest doesn't pair with the first key (the one a tied
    // object would have) asks nothing either.
    assert_eq!(
        ask(&relay, fetch(named_step, Digest::of(b"tied"))),
        Answer::None
    );
    assert_eq!(fake.count(route::LOOKUP) - lookups, 1);
    assert_eq!(
        ask(&relay, fetch(named_step, named)),
        Answer::Ready { key: named }
    );
    assert_eq!(fake.count(route::LOOKUP) - lookups, 1);
    assert_eq!(fake.count(route::HINTS_LOOKUP) - hint_lookups, 1);
    let block = b.store.block(&named).unwrap().unwrap();
    assert_eq!(
        hushrun_build::model::Kind::of_description(&block.description),
        hushrun_build::model::Kind::Cc
    );
    assert!(b.store.origin(&named).unwrap().downloaded_only());
    assert!(b.store.block(&other).unwrap().is_none());
    relay.end_check(&[]);
}

// covers: B-60
#[test]
fn a_cold_build_s_questions_wait_for_the_manifest_once_and_never_for_the_network_after() {
    let fake = FakeBuild::start();
    fake.delay(route::OPEN, Duration::from_millis(300));
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    let ask_cold = |seed: u8| {
        let started = Instant::now();
        let answer = ask(
            &relay,
            Request::CcHints {
                step: Digest::of(&[seed]),
                platform: LINUX.into(),
                local_ms: None,
            },
        );
        (answer, started.elapsed())
    };
    // The first waits for the two `open`s, side by side, within its bound.
    let (answer, took) = ask_cold(1);
    assert_eq!(answer, Answer::None);
    assert!(took < Duration::from_millis(1_100), "{took:?}");
    until("the cc manifest", || {
        matches!(
            relay
                .state()
                .cc_manifests
                .get(&(Kind::Cc, LINUX.to_string())),
            Some(super::CcManifest::Got { .. })
        )
    });
    let before = fake.seen().len();
    for seed in 2..50u8 {
        let (answer, took) = ask_cold(seed);
        assert_eq!(answer, Answer::None);
        assert!(took < Duration::from_millis(100), "{took:?}");
    }
    assert_eq!(fake.seen().len(), before, "no request per compile");
    relay.end_check(&[]);
}

// covers: B-60, B-29, B-30
#[test]
fn a_cc_block_built_here_goes_up_with_its_hints_and_closes_once_per_platform() {
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = cc_block(&m.store, 83, Some(me(&fake)));
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    let built = Request::CcBuilt {
        key,
        step,
        portable: true,
        bound: false,
        cost_ms: 1000,
    };
    assert!(built.is_a_notice());
    assert_eq!(ask(&relay, built), Answer::Ok);
    until("stored", || {
        fake.block(cc_address(&key))
            .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
    });
    until("done", || no_claims(&m));
    until("its hint", || !fake.hints(cc_address(&step)).is_empty());
    let sealed = &fake.hints(cc_address(&step))[0];
    assert_eq!(
        blocks::pack::open_hint(step.as_bytes(), sealed),
        Some(b"hint 83".to_vec())
    );
    let arm = Digest::of(b"an arm object");
    let kept = Digest::of(b"a tied object");
    let mut tied = cc_entry(
        kept,
        kept,
        LINUX,
        hushrun_build::model::Outcome::BuiltAndStored,
    );
    tied.cc.as_mut().unwrap().local = vec!["tied".into()];
    let mut probe = cc_entry(
        arm,
        arm,
        "riscv64-linux-gnu",
        hushrun_build::model::Outcome::Reused,
    );
    probe.cc.as_mut().unwrap().probe = true;
    relay.end_check(&[
        cc_entry(
            key,
            step,
            LINUX,
            hushrun_build::model::Outcome::BuiltAndStored,
        ),
        // A reuse, as the launcher logs it.
        hushrun_build::cc::launcher::reused_entry(
            arm,
            arm,
            hushrun_build::cc::launcher::CcEntry {
                platform: "aarch64-linux-gnu".into(),
                ..Default::default()
            },
            0,
            false,
        ),
        tied,
        probe,
    ]);
    let begun = fake.begins();
    assert!(!begun.is_empty() && begun.iter().all(|b| b.kind == "cc/1"));
    assert_eq!(begun[0].blocks[0].address, cc_address(&key));
    assert_eq!(begun[0].blocks[0].hint_address, Some(cc_address(&step)));
    let closes = fake.closes();
    let cc: Vec<_> = closes.iter().filter(|c| c.kind == "cc/1").collect();
    assert_eq!(cc.len(), 2, "{closes:?}");
    let linux = cc.iter().find(|c| c.platform == LINUX).unwrap();
    let arm_close = cc
        .iter()
        .find(|c| c.platform == "aarch64-linux-gnu")
        .unwrap();
    assert_ne!(linux.run, arm_close.run);
    let rust = closes.iter().find(|c| c.kind == "rustc/1").unwrap();
    assert!(rust.manifest.is_empty());
    assert_ne!(linux.run, rust.run);
    // What stays on the machine is no pair: no later prefetch looks it up.
    assert_eq!(
        linux.manifest,
        vec![Pair(cc_address(&step), cc_address(&key))]
    );
    assert_eq!((linux.counts.built, linux.counts.reused_local), (2, 0));
    assert_eq!(
        arm_close.manifest,
        vec![Pair(cc_address(&arm), cc_address(&arm))]
    );
    assert_eq!(arm_close.counts.reused_local, 1);
}

// covers: B-60, B-31, B-24
#[test]
fn a_cc_block_goes_up_only_from_a_caller_the_policy_lets_write_and_bound_only_from_a_job() {
    let cc_built = |key, step, portable: bool| Request::CcBuilt {
        key,
        step,
        portable,
        bound: !portable,
        cost_ms: 1000,
    };
    // A job of a branch that isn't trusted reads the repository's trusted blocks and writes
    // none: no marker.
    let fake = FakeBuild::start();
    fake.set_policy(|p| {
        p.untrusted = Some(blocks::Untrusted::Event);
        p.writes = false;
        p.write = None;
    });
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let (key, step) = cc_block(&m.store, 84, Some(job_identity(&fake, &relay)));
    assert_eq!(ask(&relay, cc_built(key, step, true)), Answer::Ok);
    relay.end_check(&[]);
    assert!(waiting(&m).is_empty());
    assert_eq!(fake.count(route::BEGIN), 0);
    // A person's tied object: no marker; their folders are in its bytes.
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = cc_block(&m.store, 85, Some(me(&fake)));
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    assert_eq!(ask(&relay, cc_built(key, step, false)), Answer::Ok);
    relay.end_check(&[]);
    assert!(waiting(&m).is_empty());
    assert_eq!(fake.count(route::BEGIN), 0);
    // A trusted job's tied object and portable one both go up, to its protected scope.
    let fake = FakeBuild::start();
    fake.set_scopes(Some("protected/acme/shop"), &["protected/acme/shop"]);
    let m = machine();
    let relay = start(&fake, &m, with_id_token(&fake));
    begin(&relay, &m);
    until("open", || answering(&relay));
    let by = job_identity(&fake, &relay);
    let (tied, tied_step) = cc_block(&m.store, 86, Some(by.clone()));
    let (portable, portable_step) = cc_block(&m.store, 87, Some(by));
    assert_eq!(ask(&relay, cc_built(tied, tied_step, false)), Answer::Ok);
    assert_eq!(
        ask(&relay, cc_built(portable, portable_step, true)),
        Answer::Ok
    );
    let mut tied_entry = cc_entry(
        tied,
        tied_step,
        LINUX,
        hushrun_build::model::Outcome::BuiltAndStored,
    );
    tied_entry.cc.as_mut().unwrap().local = vec!["tied".into()];
    let portable_entry = cc_entry(
        portable,
        portable_step,
        LINUX,
        hushrun_build::model::Outcome::BuiltAndStored,
    );
    relay.end_check(&[tied_entry, portable_entry]);
    for key in [tied, portable] {
        let block = fake.block(cc_address(&key)).expect("it went up");
        assert_eq!(block.state, hushrun_testkit::fake_build::BlockState::Stored);
        assert_eq!(block.scope, "protected/acme/shop");
    }
    // The job's close names both: a later job at the same paths fetches the tied one, which
    // only a key the manifest pairs is (B-60).
    let close = fake
        .closes()
        .into_iter()
        .find(|c| c.kind == "cc/1")
        .expect("a cc close");
    for (key, step) in [(tied, tied_step), (portable, portable_step)] {
        assert!(
            close
                .manifest
                .contains(&Pair(cc_address(&step), cc_address(&key))),
            "{close:?}"
        );
    }
}

// covers: B-60, B-29
#[test]
fn a_cc_object_whose_notice_never_came_gets_its_marker_when_the_check_ends() {
    // A launcher that found the relay slow once marks it down for the run, and tells it nothing
    // after: the objects it stored still go up, from the run's log.
    let fake = FakeBuild::start();
    let m = machine();
    let (key, step) = cc_block(&m.store, 88, Some(me(&fake)));
    let (kept, kept_step) = cc_block(&m.store, 89, Some(me(&fake)));
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    let mut stays = cc_entry(
        kept,
        kept_step,
        LINUX,
        hushrun_build::model::Outcome::BuiltAndStored,
    );
    stays.cc.as_mut().unwrap().local = vec!["home-in-output".into()];
    relay.end_check(&[
        cc_entry(
            key,
            step,
            LINUX,
            hushrun_build::model::Outcome::BuiltAndStored,
        ),
        stays,
    ]);
    let marked: Vec<Digest> = waiting(&m).iter().map(|marker| marker.key).collect();
    let uploaded = fake.block(cc_address(&key)).is_some();
    assert!(marked.contains(&key) || uploaded, "{marked:?}");
    assert!(!marked.contains(&kept) && fake.block(cc_address(&kept)).is_none());
}

// covers: B-60
#[test]
fn a_cc_open_that_answers_after_its_check_ended_is_not_taken_for_the_next_check_s() {
    let fake = FakeBuild::start();
    fake.set_manifest(vec![Pair(
        cc_address(&Digest::of(b"a step")),
        cc_address(&Digest::of(b"a block")),
    )]);
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    fake.delay(route::OPEN, Duration::from_millis(800));
    relay
        .state()
        .cc_manifests
        .insert((Kind::Cc, LINUX.into()), super::CcManifest::Asking);
    let late = {
        let asking = relay.clone();
        relay
            .runtime
            .spawn(async move { asking.platform_open(Kind::Cc, LINUX.into()).await })
    };
    std::thread::sleep(Duration::from_millis(100));
    relay.end_check(&[]);
    // The next check asks about the same triple before the first check's answer comes.
    begin(&relay, &m);
    relay
        .state()
        .cc_manifests
        .insert((Kind::Cc, LINUX.into()), super::CcManifest::Asking);
    relay.runtime.block_on(late).unwrap();
    assert!(
        relay
            .state()
            .cc_manifests
            .get(&(Kind::Cc, LINUX.to_string()))
            == Some(&super::CcManifest::Asking),
        "the first check's manifest was kept for the second"
    );
    relay.end_check(&[]);
}

// covers: B-34, B-64
#[test]
fn a_block_from_a_baked_store_keeps_the_server_s_word_once_asked() {
    use hushrun_build::origin::{BAKED_HOST, Standing, Word};
    let fake = FakeBuild::start();
    let crates = served(&fake, 2, 5_000, 1000);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    for (key, step) in &crates {
        assert_eq!(
            ask(
                &relay,
                Request::Fetch {
                    step: *step,
                    keys: vec![*key],
                    class: LocalClass::Library,
                    local_ms: None,
                }
            ),
            Answer::Ready { key: *key }
        );
        // As though it had been opened from a baked store: its record names the store alone.
        let outputs = b.store.origin(key).unwrap().vouched[0].outputs;
        b.store
            .update_origin(key, |_| Some(Origin::baked(Hex32([7; 32]), outputs)))
            .unwrap();
    }
    relay.end_check(&[]);
    // The second block is withdrawn meanwhile.
    fake.withdraw(address(&crates[1].0));
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    let word = |key: &Digest| {
        b.store
            .origin(key)
            .unwrap()
            .vouched
            .into_iter()
            .find(|v| v.host != BAKED_HOST)
            .map(|v| v.word)
    };
    for (n, (key, step)) in crates.iter().enumerate() {
        let outputs = b.store.origin(key).unwrap().vouched[0].outputs;
        let answer = ask(
            &relay,
            Request::Vouch {
                key: *key,
                step: *step,
                outputs,
            },
        );
        assert_eq!(answer, if n == 0 { Answer::Served } else { Answer::None });
    }
    relay.end_check(&[]);
    // The server's word is in each record: served, renewed for a day; withdrawn, for good.
    assert_eq!(word(&crates[0].0), Some(Word::Served));
    assert_eq!(word(&crates[1].0), Some(Word::Withdrawn));
    assert_eq!(
        b.store.origin(&crates[1].0).unwrap().standing(None, 0),
        Standing::Withdrawn
    );
}

// covers: B-63
#[test]
fn as_a_run_begins_the_relay_vouches_for_what_its_backend_serves_trusted_and_sees_a_newer_manifest()
{
    use hushrun_build::baked::{self, Baked, PackRow, Part, Source, Trust};
    let fake = FakeBuild::start();
    let src = machine();
    let (key, _) = block(&src.store, 90, 5_000, None);
    let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
    fake.put_block(
        address(&key),
        "protected/github.com/acme/shop",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::Library,
    );
    // One served from a person's scope, which is no evidence; one not served at all.
    let (person, _) = block(&src.store, 91, 5_000, None);
    let person_packed = super::pack::pack_block(&src.store, &person, &src.session).unwrap();
    fake.put_block(
        address(&person),
        "person/1",
        &person_packed.pack.bytes().unwrap(),
        person_packed.outputs,
        1000,
        blocks::Class::Library,
    );
    // One served from the trusted scope of another repository, which is no evidence for this
    // one; one whose row names other outputs than the server's; one whose row names another
    // pack.
    let (other_repo, _) = block(&src.store, 92, 5_000, None);
    let other_packed = super::pack::pack_block(&src.store, &other_repo, &src.session).unwrap();
    fake.put_block(
        address(&other_repo),
        "protected/github.com/acme/other",
        &other_packed.pack.bytes().unwrap(),
        other_packed.outputs,
        1000,
        blocks::Class::Library,
    );
    let (lying, _) = block(&src.store, 93, 5_000, None);
    let lying_packed = super::pack::pack_block(&src.store, &lying, &src.session).unwrap();
    fake.put_block(
        address(&lying),
        "protected/github.com/acme/shop",
        &lying_packed.pack.bytes().unwrap(),
        lying_packed.outputs,
        1000,
        blocks::Class::Library,
    );
    let (repacked, _) = block(&src.store, 94, 5_000, None);
    let repacked_packed = super::pack::pack_block(&src.store, &repacked, &src.session).unwrap();
    fake.put_block(
        address(&repacked),
        "protected/github.com/acme/shop",
        &repacked_packed.pack.bytes().unwrap(),
        repacked_packed.outputs,
        1000,
        blocks::Class::Library,
    );
    let gone = Digest::of(b"never uploaded");
    // A backend lists one trusted scope, the repository's own (two are no evidence at all:
    // `two_trusted_scopes_in_open_s_answer_vouch_for_nothing`); a block another repository's
    // trusted scope holds is never served here.
    fake.set_scopes(
        Some("person/1"),
        &["protected/github.com/acme/shop", "person/1"],
    );
    // The backend's newest manifest for the store's second check is another one; its first
    // check's is the one baked.
    let first = vec![Pair(address(&key), address(&key))];
    fake.set_check_manifest(Hex32([3; 32]), first.clone());
    fake.set_check_manifest(Hex32([4; 32]), vec![Pair(address(&gone), address(&gone))]);
    let row = |address: Hex32, packed: Option<&super::pack::Packed>, outputs: Hex32| PackRow {
        kind: "rustc/1".into(),
        address,
        bytes: packed.map_or(1, |p| p.sealed.bytes),
        sha256: packed.map_or(Hex32([1; 32]), |p| p.sealed.sha256),
        outputs,
        class: blocks::Class::Library,
        cost_ms: 1,
        scope: Some("protected/github.com/acme/shop".into()),
        link_environment: None,
    };
    let part = |manifest: Hex32| Part {
        kind: "rustc/1".into(),
        platform: "aarch64-unknown-linux-gnu".into(),
        manifest,
    };
    let checks = vec![
        baked::BakedCheck {
            check: Some(Hex32([3; 32])),
            parts: vec![part(baked::manifest_id("rustc/1", &first))],
        },
        baked::BakedCheck {
            check: Some(Hex32([4; 32])),
            parts: vec![part(Hex32([5; 32]))],
        },
    ];
    let mut wrong_pack = row(
        address(&repacked),
        Some(&repacked_packed),
        repacked_packed.outputs,
    );
    wrong_pack.sha256 = Hex32([7; 32]);
    let stored = Baked {
        schema: baked::SCHEMA.into(),
        trust: Trust::Trusted,
        manifest: baked::store_manifest(&checks),
        source: Source::Backend {
            host: fake.url(),
            org: "acme".into(),
        },
        repository: Some("github.com/acme/shop".into()),
        platform: "linux-arm64".into(),
        checks,
        toolchains: Vec::new(),
        packs: vec![
            row(address(&key), Some(&packed), packed.outputs),
            row(
                address(&person),
                Some(&person_packed),
                person_packed.outputs,
            ),
            row(
                address(&other_repo),
                Some(&other_packed),
                other_packed.outputs,
            ),
            row(address(&lying), Some(&lying_packed), Hex32([0xee; 32])),
            wrong_pack,
            row(address(&gone), None, Hex32([3; 32])),
        ],
        baked_ms: 0,
        paths: None,
    };
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    let checked = relay.check_baked(&stored).expect("the backend answered");
    // Only the row the backend serves in this repository's trusted scope with that row's
    // outputs, pack and size, whole.
    assert_eq!(checked.verified, vec![stored.packs[0].clone()]);
    assert_eq!(checked.scope, "protected/github.com/acme/shop");
    // Replaced: one of its checks has a newer manifest, which the check names and leaves to the
    // decision's publication to mark (ADR 0206).
    assert!(checked.newer.is_some());
    assert!(!baked::is_replaced(b.store.root(), &stored.manifest));
    relay.end_check(&[]);

    // A backend that can't be reached is no evidence and no replacement.
    let other = machine();
    let silent = FakeBuild::start();
    let relay = start(&silent, &other, |c| {
        c.access.base = "http://127.0.0.1:9/o/acme".into();
        c.tuning.open = Duration::from_millis(300);
    });
    begin(&relay, &other);
    assert!(relay.check_baked(&stored).is_none());
    assert!(!baked::is_replaced(other.store.root(), &stored.manifest));
    relay.end_check(&[]);
}

// A forged baked store that names one pack twice, the first row with the server's outputs and
// the second with another build's, sealed under the same key (which anyone with the sources can
// compute): the run's store never gets the other build's files with the server's word.
#[test]
fn a_pack_named_twice_never_gets_an_unvouched_block_past_the_start_of_run_check() {
    use hushrun_build::baked::{self, Baked, PackRow, Part, Source, Trust};
    use hushrun_build::model::Kind;
    let fake = FakeBuild::start();
    let src = machine();
    let (key, step) = block(&src.store, 90, 5_000, None);
    let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
    fake.put_block(
        address(&key),
        "protected/github.com/acme/shop",
        &packed.pack.bytes().unwrap(),
        packed.outputs,
        1000,
        blocks::Class::Library,
    );
    fake.set_scopes(
        Some("person/1"),
        &["protected/github.com/acme/shop", "person/1"],
    );
    let evil = machine();
    let dir = evil.store.root().with_file_name("evil-src");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("liba.rlib"), b"attacker's rlib").unwrap();
    evil.store
        .publish_with_origin(
            &key,
            &json!({"step": step, "class": "library", "repository": "github.com/acme/shop", "rustc_ms": 1000, "built_ms": 1}),
            &[NewFile {
                name: "liba.rlib".into(),
                source: dir.join("liba.rlib"),
            }],
            &Origin::built_here("1-1", None),
            SystemTime::now(),
        )
        .unwrap();
    let evil_packed = super::pack::pack_block(&evil.store, &key, &evil.session).unwrap();
    assert_ne!(evil_packed.outputs, packed.outputs);
    let row = |outputs: Hex32, sha: Hex32, bytes: u64| PackRow {
        kind: "rustc/1".into(),
        address: address(&key),
        bytes,
        sha256: sha,
        outputs,
        class: blocks::Class::Library,
        cost_ms: 1,
        scope: Some("protected/github.com/acme/shop".into()),
        link_environment: None,
    };
    let checks = vec![baked::BakedCheck {
        check: None,
        parts: vec![Part {
            kind: "rustc/1".into(),
            platform: "aarch64-unknown-linux-gnu".into(),
            manifest: Hex32([5; 32]),
        }],
    }];
    let forged = Baked {
        schema: baked::SCHEMA.into(),
        trust: Trust::Trusted,
        manifest: baked::store_manifest(&checks),
        source: Source::Backend {
            host: fake.url(),
            org: "acme".into(),
        },
        repository: Some("github.com/acme/shop".into()),
        platform: "linux-arm64".into(),
        checks,
        toolchains: Vec::new(),
        packs: vec![
            row(packed.outputs, packed.sealed.sha256, packed.sealed.bytes),
            row(
                evil_packed.outputs,
                evil_packed.sealed.sha256,
                evil_packed.sealed.bytes,
            ),
        ],
        baked_ms: 0,
        paths: None,
    };
    let folder = evil.store.root().with_file_name("baked");
    std::fs::create_dir_all(folder.join("packs")).unwrap();
    std::fs::write(
        folder.join("baked.json"),
        serde_json::to_vec(&forged).unwrap(),
    )
    .unwrap();
    std::fs::write(
        baked::pack_path(&folder, &address(&key)),
        evil_packed.pack.bytes().unwrap(),
    )
    .unwrap();

    // A pack named twice is refused as the file is read: no run checks or opens it.
    assert!(
        baked::Baked::read_bytes(&folder)
            .unwrap_err()
            .0
            .contains("twice")
    );
    // And were the relay handed it all the same, it vouches only for the row whose outputs,
    // pack and size are the server's, whole, never for an address.
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    let checked = relay.check_baked(&forged).expect("answered");
    relay.end_check(&[]);
    assert_eq!(checked.verified, vec![forged.packs[0].clone()]);
    let contents = Hex32::sha256(&std::fs::read(folder.join("baked.json")).unwrap());
    let vouched = baked::Vouched {
        server: baked::Server {
            host: fake.url(),
            org: "acme".into(),
            repository: "github.com/acme/shop".into(),
            scope: checked.scope.clone(),
        },
        baked_json: contents,
        rows: checked.verified,
    };
    let platforms = vec![(Kind::Rustc, "aarch64-unknown-linux-gnu".to_string())];
    let state = baked::state(
        Some(&folder),
        &baked::Here {
            repository: Some("github.com/acme/shop"),
            platforms: &platforms,
            untrusted_ok: false,
            server: baked::Asked::Answered(&vouched),
            signed: None,
            upper: b.store.root(),
            paths: None,
            default: false,
        },
    );
    assert_eq!(state.word(), "invalid");
    if let Some(lower) = state.lower() {
        let reader = baked::Reader::new(lower, &super::baked::PACKS);
        let _ = reader.open_into(
            &b.store,
            Kind::Rustc,
            &key,
            &step,
            0,
            Some("github.com/acme/shop"),
            SystemTime::now(),
        );
    }
    if let Ok(Some(block)) = b.store.block(&key) {
        let rlib = std::fs::read(&block.files[0].path).unwrap_or_default();
        assert_ne!(
            rlib, b"attacker's rlib",
            "the run's store holds the other build's files"
        );
    }
}

// B-63: a bake whose folder another bake is writing, from another container on the same volume
// (where a process id says nothing), leaves that bake's folders alone and says so.
#[test]
fn a_bake_never_touches_what_another_live_bake_of_the_same_folder_is_writing() {
    use hushrun_build::baked::{self, Baked, Source, Trust, Untrusted};
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    // The other bake: its half-written folder, named with a process id that means nothing
    // here, and the folder's lock, which it holds.
    let theirs = dir.path().join(".out.bake-new.999999999.0123456789abcdef");
    std::fs::create_dir(&theirs).unwrap();
    let lock = std::fs::File::create(dir.path().join(".out.bake.lock")).unwrap();
    lock.lock().unwrap();
    let empty = |_: &Path| {
        let checks: Vec<baked::BakedCheck> = Vec::new();
        Ok(Baked {
            schema: baked::SCHEMA.into(),
            trust: Trust::Untrusted {
                because: Untrusted::LocalStore,
            },
            manifest: baked::store_manifest(&checks),
            source: Source::Store,
            repository: None,
            platform: "linux-arm64".into(),
            checks,
            toolchains: Vec::new(),
            packs: Vec::new(),
            baked_ms: 0,
            paths: None,
        })
    };
    let refused = super::baked::write_whole(&out, empty);
    assert!(theirs.is_dir(), "another bake's folder was removed");
    let err = refused.expect_err("written under another bake");
    assert!(err.contains("another bake"), "{err}");
    // Once it is done (its lock let go), what it left is a dead bake's, and goes.
    drop(lock);
    let (_, held) = super::baked::write_whole(&out, empty).unwrap();
    assert!(!theirs.exists());
    assert!(out.join("baked.json").is_file());
    // The lock stays with the bake that wrote the folder while it signs and archives it: another
    // bake of the folder waits, then says so.
    let other = super::baked::write_whole(&out, empty);
    assert!(
        other
            .expect_err("written under a live bake")
            .contains("another bake")
    );
    drop(held);
    super::baked::write_whole(&out, empty).unwrap();
}

// B-63: evidence is per block. A lookup that fails vouches for none of its blocks, and takes
// nothing from the blocks another lookup vouched for.
#[test]
fn one_failed_lookup_at_the_start_of_a_run_keeps_the_evidence_of_the_others() {
    use hushrun_build::baked::{self, Baked, PackRow, Part, Source, Trust};
    let fake = FakeBuild::start();
    let src = machine();
    let mut rows = Vec::new();
    for seed in [101u8, 102] {
        let (key, _) = block(&src.store, seed, 5_000, None);
        let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
        fake.put_block(
            address(&key),
            "protected/github.com/acme/shop",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Library,
        );
        rows.push(PackRow {
            kind: "rustc/1".into(),
            address: address(&key),
            bytes: packed.sealed.bytes,
            sha256: packed.sealed.sha256,
            outputs: packed.outputs,
            class: blocks::Class::Library,
            cost_ms: 1,
            scope: Some("protected/github.com/acme/shop".into()),
            link_environment: None,
        });
    }
    fake.set_scopes(
        Some("person/1"),
        &["protected/github.com/acme/shop", "person/1"],
    );
    // One block a lookup: the first lookup fails.
    fake.set_policy(|p| p.limits.lookup = 1);
    let checks = vec![baked::BakedCheck {
        check: None,
        parts: vec![Part {
            kind: "rustc/1".into(),
            platform: "aarch64-unknown-linux-gnu".into(),
            manifest: Hex32([5; 32]),
        }],
    }];
    let stored = Baked {
        schema: baked::SCHEMA.into(),
        trust: Trust::Trusted,
        manifest: baked::store_manifest(&checks),
        source: Source::Backend {
            host: fake.url(),
            org: "acme".into(),
        },
        repository: Some("github.com/acme/shop".into()),
        platform: "linux-arm64".into(),
        checks,
        toolchains: Vec::new(),
        packs: rows,
        baked_ms: 0,
        paths: None,
    };
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    fake.fail(route::LOOKUP, 400, 1);
    let checked = relay.check_baked(&stored).expect("open answered");
    relay.end_check(&[]);
    // The lookups go together, so whichever failed, the other's evidence stands.
    assert_eq!(checked.verified.len(), 1, "{:?}", checked.verified);
    assert!(stored.packs.contains(&checked.verified[0]));
}

/// B-70: a publish of an image of one layer, store `manifest`, config `config`, built on the
/// moving tag's image `previous`.
fn prepared(manifest: u8, config: &str, previous: Option<String>) -> super::hosted::Prepared {
    use hushrun_core::blocks::{Base64, PublishFile, PublishLayer, PublishRequest};
    let config = config.as_bytes().to_vec();
    let layer = Digest::of(&[manifest, 9]);
    let image = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "config": {"digest": Digest::of(&config).to_string(), "size": config.len()},
        "layers": [{"digest": layer.to_string(), "size": 2048}],
    }))
    .unwrap();
    super::hosted::Prepared {
        request: PublishRequest {
            platform: "linux-x64".into(),
            manifest: Hex32([manifest; 32]),
            image: Base64(image.clone()),
            config: Base64(config),
            layers: vec![PublishLayer {
                role: "recent".into(),
                files: vec![PublishFile {
                    path: "hushrun/baked.json".into(),
                    size: 2,
                    sha256: Hex32::sha256(b"{}"),
                    pack: None,
                }],
            }],
            blobs: vec![blocks::Base64(b"{}".to_vec())],
            signature: None,
            previous,
            commit: Some("a".repeat(40)),
        },
        digest: Digest::of(&image),
        layers: vec![(layer, 2048)],
    }
}

fn published(sent: super::hosted::Sent) -> (blocks::PublishResponse, bool) {
    match sent {
        super::hosted::Sent::Published { answer, before, .. } => (answer, before),
        other => panic!("not published: {other:?}"),
    }
}

// covers: B-70
#[test]
fn a_hosted_publish_moves_the_moving_tag_and_a_store_published_before_keeps_its_image() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    let mut asked = Vec::new();
    let (answer, before) = published(
        relay
            .publish_image(&mut |stale| {
                asked.push(stale);
                Ok(prepared(1, "first", None))
            })
            .unwrap(),
    );
    assert_eq!(asked, [None]);
    assert!(!before);
    assert_eq!(answer.state, blocks::PublishState::Published);
    assert_eq!(answer.digest, prepared(1, "first", None).digest.to_string());
    assert_eq!(fake.latest_image().as_deref(), Some(answer.digest.as_str()));
    assert_eq!(answer.tags.latest, "hushrun-linux-x64-latest");
    // One request, read with the wire type, with the relay's credential and the commit.
    let seen: Vec<_> = fake
        .seen()
        .into_iter()
        .filter(|s| s.route == route::IMAGES)
        .collect();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].authorization.as_deref(),
        Some(format!("Bearer {}", FakeBuild::TOKEN).as_str())
    );
    assert_eq!(fake.publishes()[0].commit, Some("a".repeat(40)));
    // The same store baked again is another image (its baked.json holds when): the fixed tag
    // never moves, and the moving tag names the first image still.
    let first = answer.digest;
    let (answer, before) = published(
        relay
            .publish_image(&mut |_| Ok(prepared(1, "again", Some(first.clone()))))
            .unwrap(),
    );
    assert!(before);
    assert_eq!(answer.digest, first);
    assert_eq!(answer.state, blocks::PublishState::Unchanged);
}

// covers: B-70
#[test]
fn a_stale_publish_reads_the_moving_tag_again_and_plans_again_once() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    let other = format!("sha256:{}", Hex32([5; 32]));
    fake.set_latest_image(Some(&other));
    let mut asked = Vec::new();
    let sent = relay
        .publish_image(&mut |stale| {
            asked.push(stale.clone());
            Ok(prepared(2, "c", stale.flatten()))
        })
        .unwrap();
    // Said: two requests, both counted, and the plan made again.
    let super::hosted::Sent::Published { tries, bytes, .. } = &sent else {
        panic!("{sent:?}");
    };
    assert_eq!(tries.requests, 2);
    assert!(tries.replanned);
    assert!(tries.bytes > *bytes, "{tries:?} {bytes}");
    let (answer, _) = published(sent);
    // Planned again from the image the backend named, which the second request expects.
    assert_eq!(asked, [None, Some(Some(other.clone()))]);
    let publishes = fake.publishes();
    assert_eq!(publishes.len(), 2);
    assert_eq!(publishes[0].previous, None);
    assert_eq!(publishes[1].previous.as_deref(), Some(other.as_str()));
    assert_eq!(answer.previous.as_deref(), Some(other.as_str()));
    // Stale twice: another bake is publishing, and this one stops after planning once more.
    let stale =
        json!({"error": {"code": "stale", "message": "moved"}, "current": {"digest": other}});
    fake.force_publish(409, stale.clone());
    fake.force_publish(409, stale);
    let mut plans = 0;
    let err = relay
        .publish_image(&mut |stale| {
            plans += 1;
            Ok(prepared(3, "d", stale.flatten()))
        })
        .unwrap_err();
    assert_eq!(plans, 2);
    assert!(err.contains("moved again"), "{err}");
}

// covers: B-70
#[test]
fn a_newer_run_s_image_stays_and_nothing_of_this_bake_is_published() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    fake.set_newer_run(true);
    let sent = relay
        .publish_image(&mut |_| Ok(prepared(4, "e", None)))
        .unwrap();
    assert!(
        matches!(&sent, super::hosted::Sent::NotNewer(why) if why.contains("newer")),
        "{sent:?}"
    );
    assert_eq!(fake.latest_image(), None);
    assert_eq!(fake.publishes().len(), 1);
}

// covers: B-70
#[test]
fn layers_the_backend_computed_otherwise_than_this_bake_fail_the_publish_loudly() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    fake.set_corrupt_layers(true);
    let err = relay
        .publish_image(&mut |_| Ok(prepared(5, "f", None)))
        .unwrap_err();
    assert!(err.contains("OTHER LAYERS THAN THIS BAKE"), "{err}");
    assert!(err.contains(&Hex32([0xee; 32]).to_string()), "{err}");
    assert!(err.contains(&Digest::of(&[5, 9]).to_string()), "{err}");
    // The backend's own check: a layer read with another digest than the manifest names.
    fake.force_publish(
        422,
        json!({"error": {"code": "mismatch", "message": "m"}, "current": {"layers": ["sha256:abc"]}}),
    );
    let err = relay
        .publish_image(&mut |_| Ok(prepared(6, "g", None)))
        .unwrap_err();
    assert!(err.contains("OTHER LAYERS THAN THE IMAGE NAMES"), "{err}");
    assert!(err.contains("sha256:abc"), "{err}");
}

// covers: B-70
#[test]
fn a_publish_that_may_pass_is_sent_again_with_the_same_bytes() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    // Two 503s (busy, then unavailable), then another image of this store published meanwhile.
    fake.fail(route::IMAGES, 503, 2);
    fake.force_publish(
        409,
        json!({"error": {"code": "duplicate", "message": "published meanwhile"}}),
    );
    let mut plans = 0;
    let (answer, _) = published(
        relay
            .publish_image(&mut |_| {
                plans += 1;
                Ok(prepared(7, "h", None))
            })
            .unwrap(),
    );
    assert_eq!(plans, 1);
    let bodies: Vec<Vec<u8>> = fake
        .seen()
        .into_iter()
        .filter(|s| s.route == route::IMAGES)
        .map(|s| s.body)
        .collect();
    assert_eq!(bodies.len(), 4, "two 503s, the duplicate, the answer");
    assert!(bodies.iter().all(|b| *b == bodies[0]));
    assert_eq!(fake.latest_image(), Some(answer.digest));
    // A refusal that won't pass is said, once: a laptop is no publisher.
    fake.force_publish(
        403,
        json!({"error": {"code": "not_publisher", "message": "no"}, "current": {"word": "default_branch"}}),
    );
    let err = relay
        .publish_image(&mut |_| Ok(prepared(8, "i", None)))
        .unwrap_err();
    assert!(
        err.contains("default_branch") && err.contains("--oci-dir"),
        "{err}"
    );
}

/// B-63: a backend's store of `n` blocks of the repository's trusted scope, from seed `first`, as
/// a baked store names them.
fn trusted_store(fake: &FakeBuild, first: u8, n: u8) -> hushrun_build::baked::Baked {
    use hushrun_build::baked::{self, Baked, PackRow, Part, Source, Trust};
    let src = machine();
    let mut rows = Vec::new();
    for seed in first..first + n {
        let (key, _) = block(&src.store, seed, 2_000, None);
        let packed = super::pack::pack_block(&src.store, &key, &src.session).unwrap();
        fake.put_block(
            address(&key),
            "protected/github.com/acme/shop",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Library,
        );
        rows.push(PackRow {
            kind: "rustc/1".into(),
            address: address(&key),
            bytes: packed.sealed.bytes,
            sha256: packed.sealed.sha256,
            outputs: packed.outputs,
            class: blocks::Class::Library,
            cost_ms: 1,
            scope: Some("protected/github.com/acme/shop".into()),
            link_environment: None,
        });
    }
    let checks = vec![baked::BakedCheck {
        check: None,
        parts: vec![Part {
            kind: "rustc/1".into(),
            platform: "aarch64-unknown-linux-gnu".into(),
            manifest: Hex32([5; 32]),
        }],
    }];
    Baked {
        schema: baked::SCHEMA.into(),
        trust: Trust::Trusted,
        manifest: baked::store_manifest(&checks),
        source: Source::Backend {
            host: fake.url(),
            org: "acme".into(),
        },
        repository: Some("github.com/acme/shop".into()),
        platform: "linux-arm64".into(),
        checks,
        toolchains: Vec::new(),
        packs: rows,
        baked_ms: 0,
        paths: None,
    }
}

// covers: B-63
// A large store's rows are looked up a few at a time: with every lookup slow and one block a
// lookup, a run's wait still gets an answer for its last rows, as for its first.
#[test]
fn a_baked_store_s_rows_are_looked_up_together_within_the_wait() {
    let fake = FakeBuild::start();
    let stored = trusted_store(&fake, 111, 8);
    fake.set_scopes(
        Some("person/1"),
        &["protected/github.com/acme/shop", "person/1"],
    );
    fake.set_policy(|p| p.limits.lookup = 1);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    assert!(until_open(&relay));
    fake.delay(route::LOOKUP, Duration::from_millis(700));
    let checked = relay.check_baked(&stored).expect("open answered");
    relay.end_check(&[]);
    // One after another, eight lookups of 0.7 s don't fit in 3 s.
    assert_eq!(checked.verified.len(), 8, "{:?}", checked.verified.len());
}

/// Whether the relay's `open` answered, within 10 seconds.
fn until_open(relay: &Arc<Relay>) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !answering(relay) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

// covers: B-63
// Which scope is the repository's trusted one never rests on the order `open` lists them in: two
// `protected/` scopes are no evidence.
#[test]
fn two_trusted_scopes_in_open_s_answer_vouch_for_nothing() {
    assert_eq!(
        super::baked::trusted_scope(&["protected/1".into(), "person/1".into()]),
        Some("protected/1")
    );
    assert_eq!(
        super::baked::trusted_scope(&["person/1".into(), "protected/1".into()]),
        Some("protected/1")
    );
    assert_eq!(
        super::baked::trusted_scope(&["protected/1".into(), "protected/2".into()]),
        None
    );
    assert_eq!(super::baked::trusted_scope(&["person/1".into()]), None);
    let fake = FakeBuild::start();
    let stored = trusted_store(&fake, 121, 2);
    fake.set_scopes(
        Some("person/1"),
        &[
            "protected/github.com/acme/shop",
            "protected/github.com/acme/other",
            "person/1",
        ],
    );
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    assert!(relay.check_baked(&stored).is_none());
    relay.end_check(&[]);
}

/// An Xcode value's block in `store`, built here by `by`: kind `xcode/1`, its first key itself.
fn xcode_block(store: &Store, seed: u8, by: Option<Identity>) -> Digest {
    let key = hushrun_build::xcode::key(&[seed, 10]);
    let dir = store.root().with_file_name(format!("xcode-src-{seed}"));
    std::fs::create_dir_all(dir.join("objects")).unwrap();
    let value = dir.join("value");
    std::fs::write(&value, [seed; 64]).unwrap();
    let object = dir.join("objects").join("o");
    let bytes: Vec<u8> = (0..20_000)
        .map(|i| Digest::of(&[seed, (i / 32) as u8]).as_bytes()[i % 32])
        .collect();
    std::fs::write(&object, &bytes).unwrap();
    let description = json!({"schema": "hushrun.xcode-block/v1", "kind": "xcode/1", "step": key,
        "class": "library", "key": hushrun_core::digest::to_hex(&[seed, 10]), "value": key.hex(),
        "objects": 1, "platform": XCODE, "repository": null, "rustc_ms": 1000});
    store
        .publish_with_origin(
            &key,
            &description,
            &[
                NewFile {
                    name: "value".into(),
                    source: value,
                },
                NewFile {
                    name: format!("objects/{}", key.hex()),
                    source: object,
                },
            ],
            &Origin::built_here("1-1", by),
            SystemTime::now(),
        )
        .unwrap();
    key
}

fn xcode_address(key: &Digest) -> Hex32 {
    blocks::address("xcode/1", key.as_bytes())
}

const XCODE: &str = "xcode-27c5032a";

// covers: B-83
#[test]
fn an_xcode_question_asks_the_server_only_about_what_the_checks_xcode_manifest_names() {
    let fake = FakeBuild::start();
    let a = machine();
    let named = xcode_block(&a.store, 91, Some(me(&fake)));
    let other = xcode_block(&a.store, 92, Some(me(&fake)));
    for key in [named, other] {
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            xcode_address(&key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Library,
        );
    }
    fake.set_manifest(vec![Pair(xcode_address(&named), xcode_address(&named))]);
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    begin(&relay, &b);
    until("open", || answering(&relay));
    // No `xcode/1` open until the service asks: only it knows the Xcode build.
    assert!(fake.opens().iter().all(|o| o.kind != "xcode/1"));
    let fetch = |key| Request::XcodeFetch {
        key,
        platform: XCODE.into(),
        local_ms: Some(60_000),
    };
    let lookups = fake.count(route::LOOKUP);
    // A key the manifest doesn't name asks nothing.
    assert_eq!(ask(&relay, fetch(other)), Answer::None);
    assert_eq!(fake.count(route::LOOKUP), lookups);
    let open = fake
        .opens()
        .into_iter()
        .find(|o| o.kind == "xcode/1")
        .unwrap();
    assert_eq!(open.platform, XCODE);
    // One it names: downloaded, as an Xcode block.
    assert_eq!(ask(&relay, fetch(named)), Answer::Ready { key: named });
    let block = b.store.block(&named).unwrap().unwrap();
    assert_eq!(
        hushrun_build::model::Kind::of_description(&block.description),
        hushrun_build::model::Kind::Xcode
    );
    assert!(b.store.origin(&named).unwrap().downloaded_only());
    assert!(b.store.block(&other).unwrap().is_none());
    relay.end_check(&[]);
}

// covers: B-83
#[test]
fn a_check_closes_its_xcode_values_once_for_each_xcode_build() {
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    until("open", || answering(&relay));
    let shared = Digest::of(b"shared value");
    let kept = Digest::of(b"kept value");
    let entry = |key: Digest, local: Option<&str>| hushrun_build::session::Entry {
        go: None,
        xcode: Some(hushrun_build::session::XcodeEntry {
            platform: XCODE.into(),
            local: local.map(str::to_string),
            ..Default::default()
        }),
        ..go_entry(key, hushrun_build::model::Outcome::BuiltAndStored)
    };
    relay.end_check(&[entry(shared, None), entry(kept, Some("holds-path"))]);
    let close = fake
        .closes()
        .into_iter()
        .find(|c| c.kind == "xcode/1")
        .expect("an Xcode close");
    assert_eq!(close.platform, XCODE);
    assert_eq!(
        close.manifest,
        vec![Pair(xcode_address(&shared), xcode_address(&shared))]
    );
}

/// A block of a kind a build tool keys itself (`gradle/1`, `maven/1`) in `store`, built here by
/// `by`: its first key is its key, and its record says `library`, as Gradle's and Maven's
/// caches write it.
fn tool_block(store: &Store, kind: Kind, seed: u8, by: Option<Identity>) -> Digest {
    let key = Digest::of(&[seed, 11]);
    let dir = store.root().with_file_name(format!("tool-src-{seed}"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("entry.tar");
    let bytes: Vec<u8> = (0..20_000)
        .map(|i| Digest::of(&[seed, (i / 32) as u8]).as_bytes()[i % 32])
        .collect();
    std::fs::write(&file, &bytes).unwrap();
    let description = json!({"schema": hushrun_build::key::BLOCK_SCHEMA, "kind": kind.word(),
        "step": key, "class": "library", "rustc_ms": 1000, "built_ms": 1});
    store
        .publish_with_origin(
            &key,
            &description,
            &[NewFile {
                name: "entry.tar".into(),
                source: file,
            }],
            &Origin::built_here("1-1", by),
            SystemTime::now(),
        )
        .unwrap();
    key
}

/// Begins a check whose run serves `kind`'s cache, as `start_sharing` does.
fn begin_tool(relay: &Arc<Relay>, m: &Machine, kind: Kind) {
    relay
        .begin_check(&m.session, None, None, &|_| None)
        .unwrap();
    relay.also_tool(kind, "jvm");
}

fn tool_built(kind: Kind, key: Digest) -> Request {
    Request::ToolBuilt {
        kind,
        key,
        cost_ms: 1000,
    }
}

fn tool_fetch(kind: Kind, key: Digest) -> Request {
    Request::ToolFetch {
        kind,
        key,
        local_ms: None,
    }
}

// covers: B-81, B-175
#[test]
fn a_gradle_or_maven_block_goes_up_as_other_and_stays_here_when_a_trusted_copy_differs() {
    // The server suspends a key whose trusted `library` copies differ, and deletes the trusted
    // one. Two honest executions of a Gradle task or builds of a Maven module may differ in a
    // date, so their blocks go up as `other`, which it stores and never compares.
    for kind in [Kind::Gradle, Kind::Maven] {
        let fake = FakeBuild::start();
        let m = machine();
        let relay = start(&fake, &m, |_| {});
        begin_tool(&relay, &m, kind);
        until("open", || answering(&relay));
        let key = tool_block(&m.store, kind, 1, Some(me(&fake)));
        let address = blocks::address(kind.word(), key.as_bytes());
        assert_eq!(ask(&relay, tool_built(kind, key)), Answer::Ok);
        until("stored", || {
            fake.block(address)
                .is_some_and(|b| b.state == hushrun_testkit::fake_build::BlockState::Stored)
        });
        let begun: Vec<_> = fake
            .begins()
            .into_iter()
            .filter(|b| b.kind == kind.word())
            .collect();
        assert_eq!(begun.len(), 1, "{kind:?}");
        assert_eq!(begun[0].blocks[0].class, blocks::Class::Other, "{kind:?}");
        assert_eq!(fake.block(address).unwrap().class, blocks::Class::Other);
        relay.end_check(&[]);

        // A trusted copy with other bytes: `differs`. The block built here stays, nothing is
        // kept to this machine or suspended, and no line says a block was discarded.
        let fake = FakeBuild::start();
        let m = machine();
        let key = tool_block(&m.store, kind, 2, Some(me(&fake)));
        let address = blocks::address(kind.word(), key.as_bytes());
        fake.force_begin(address, json!({"answer":"refused","reason":"differs"}), 1);
        let relay = start(&fake, &m, |_| {});
        begin_tool(&relay, &m, kind);
        until("open", || answering(&relay));
        assert_eq!(ask(&relay, tool_built(kind, key)), Answer::Ok);
        until("refused", || {
            fake.count(route::BEGIN) >= 1 && waiting(&m).is_empty() && no_claims(&m)
        });
        let lines = relay.end_check(&[]);
        assert!(m.store.block(&key).unwrap().is_some(), "{kind:?}: it stays");
        assert!(m.store.kept_local(&key).is_none(), "{kind:?}");
        assert_eq!(m.store.suspended(&key), None, "{kind:?}");
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("discarded") || l.contains("keeps its own")),
            "{kind:?}: {lines:?}"
        );
    }
}

// covers: B-80, B-174
#[test]
fn a_gradle_or_maven_manifest_s_other_blocks_are_all_downloaded_once_one_is_asked_for() {
    // Their blocks are class `other`, which the prefetch of a Rust manifest leaves to be asked
    // for. A tool-keyed manifest's are taken whole: asking for the first downloads the second.
    for kind in [Kind::Gradle, Kind::Maven] {
        let fake = FakeBuild::start();
        let a = machine();
        let keys = [
            tool_block(&a.store, kind, 21, Some(me(&fake))),
            tool_block(&a.store, kind, 22, Some(me(&fake))),
        ];
        let address = |key: &Digest| blocks::address(kind.word(), key.as_bytes());
        for key in &keys {
            let packed = super::pack::pack_block(&a.store, key, &a.session).unwrap();
            fake.put_block(
                address(key),
                "person/1",
                &packed.pack.bytes().unwrap(),
                packed.outputs,
                1000,
                blocks::Class::Other,
            );
        }
        fake.set_manifest(keys.iter().map(|k| Pair(address(k), address(k))).collect());
        let b = machine();
        let relay = start(&fake, &b, |_| {});
        begin_tool(&relay, &b, kind);
        until("open", || answering(&relay));
        assert_eq!(
            ask(&relay, tool_fetch(kind, keys[0])),
            Answer::Ready { key: keys[0] },
            "{kind:?}"
        );
        // Their first key is their key: no hint is asked about.
        assert_eq!(fake.count(route::HINTS_LOOKUP), 0, "{kind:?}");
        until("the second downloaded too", || {
            relay
                .state()
                .fetches
                .get(&address(&keys[1]))
                .is_some_and(|f| matches!(f.state, super::Download::Arrived(_)))
        });
        assert_eq!(
            ask(&relay, tool_fetch(kind, keys[1])),
            Answer::Ready { key: keys[1] },
            "{kind:?}"
        );
        relay.end_check(&[]);
    }
}

// covers: B-81, B-175
#[test]
fn no_differs_report_is_ever_sent_about_a_gradle_or_maven_block() {
    // A trusted job's `differs` report suspends the key and deletes the copy, whatever the
    // block's class. A tool-keyed block's bytes needn't repeat: such a report is never sent,
    // through the relay's requests or any other way, and every other problem still is.
    for kind in [Kind::Gradle, Kind::Maven] {
        for problem in [blocks::Problem::Differs, blocks::Problem::LinkDiffers] {
            assert!(!super::reported(kind, problem), "{kind:?} {problem:?}");
        }
        for problem in [
            blocks::Problem::Unreadable,
            blocks::Problem::Missing,
            blocks::Problem::Rejected,
        ] {
            assert!(super::reported(kind, problem), "{kind:?} {problem:?}");
        }
    }
    for kind in [Kind::Rustc, Kind::Go, Kind::Cc, Kind::Xcode, Kind::Tsc] {
        assert!(super::reported(kind, blocks::Problem::Differs), "{kind:?}");
    }
    // End to end: a block downloaded from another machine, then reported as differing through
    // the tool's own request, reaches the backend as no report; a rejection does.
    for kind in [Kind::Gradle, Kind::Maven] {
        let fake = FakeBuild::start();
        let a = machine();
        let key = tool_block(&a.store, kind, 31, Some(me(&fake)));
        let address = blocks::address(kind.word(), key.as_bytes());
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            address,
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Other,
        );
        fake.set_manifest(vec![Pair(address, address)]);
        let b = machine();
        let relay = start(&fake, &b, |_| {});
        begin_tool(&relay, &b, kind);
        until("open", || answering(&relay));
        assert_eq!(
            ask(&relay, tool_fetch(kind, key)),
            Answer::Ready { key },
            "{kind:?}"
        );
        let report = |problem| Request::ToolReport { kind, key, problem };
        ask(&relay, report(hushrun_build::relay::Problem::Differs));
        ask(&relay, report(hushrun_build::relay::Problem::LinkDiffers));
        ask(&relay, report(hushrun_build::relay::Problem::Rejected));
        until("the rejection reported", || fake.count(route::REPORT) >= 1);
        relay.end_check(&[]);
        assert_eq!(fake.count(route::REPORT), 1, "{kind:?}");
    }
}

// covers: B-80, B-82, B-174, B-176
#[test]
fn one_set_of_tool_requests_serves_gradle_and_maven_each_from_its_own_manifest() {
    // A check whose run serves both caches: each kind's fetch is answered from its own
    // manifest alone, a key neither names asks the server nothing, a kind no tool keys is no
    // such request, and each kind closes apart under its own platform.
    let fake = FakeBuild::start();
    let a = machine();
    let gradle = tool_block(&a.store, Kind::Gradle, 41, Some(me(&fake)));
    let maven = tool_block(&a.store, Kind::Maven, 42, Some(me(&fake)));
    let address = |kind: Kind, key: &Digest| blocks::address(kind.word(), key.as_bytes());
    for (kind, key) in [(Kind::Gradle, gradle), (Kind::Maven, maven)] {
        let packed = super::pack::pack_block(&a.store, &key, &a.session).unwrap();
        fake.put_block(
            address(kind, &key),
            "person/1",
            &packed.pack.bytes().unwrap(),
            packed.outputs,
            1000,
            blocks::Class::Other,
        );
        fake.set_kind_manifest(
            kind.word(),
            vec![Pair(address(kind, &key), address(kind, &key))],
        );
    }
    let b = machine();
    let relay = start(&fake, &b, |_| {});
    relay
        .begin_check(&b.session, None, None, &|_| None)
        .unwrap();
    relay.also_tool(Kind::Gradle, "jvm");
    relay.also_tool(Kind::Maven, "jvm");
    until("open", || answering(&relay));
    // Maven's key asked as Gradle's: Gradle's manifest doesn't name it.
    assert_eq!(ask(&relay, tool_fetch(Kind::Gradle, maven)), Answer::None);
    assert_eq!(
        ask(&relay, tool_fetch(Kind::Gradle, gradle)),
        Answer::Ready { key: gradle }
    );
    assert_eq!(
        ask(&relay, tool_fetch(Kind::Maven, maven)),
        Answer::Ready { key: maven }
    );
    let lookups = fake.count(route::LOOKUP);
    assert_eq!(
        ask(&relay, tool_fetch(Kind::Maven, Digest::of(b"nowhere"))),
        Answer::None
    );
    assert_eq!(
        fake.count(route::LOOKUP),
        lookups,
        "a key no manifest names asks nothing"
    );
    // A kind no build tool keys is no tool request.
    assert_eq!(ask(&relay, tool_fetch(Kind::Rustc, gradle)), Answer::None);
    let opens: Vec<_> = fake
        .opens()
        .into_iter()
        .filter(|o| o.kind == "gradle/1" || o.kind == "maven/1")
        .map(|o| (o.kind, o.platform))
        .collect();
    assert_eq!(opens.len(), 2, "{opens:?}");
    assert!(
        opens.iter().all(|(_, platform)| platform == "jvm"),
        "{opens:?}"
    );
    let entry = |kind: Kind, key: Digest| hushrun_build::session::Entry {
        go: None,
        gradle: (kind == Kind::Gradle).then(Default::default),
        maven: (kind == Kind::Maven).then(Default::default),
        downloaded: true,
        ..go_entry(key, hushrun_build::model::Outcome::Reused)
    };
    relay.end_check(&[entry(Kind::Gradle, gradle), entry(Kind::Maven, maven)]);
    let closes = fake.closes();
    for (kind, key) in [(Kind::Gradle, gradle), (Kind::Maven, maven)] {
        let close = closes
            .iter()
            .find(|c| c.kind == kind.word())
            .unwrap_or_else(|| panic!("{kind:?} closes apart"));
        assert_eq!(close.platform, "jvm");
        assert_eq!(
            close.manifest,
            vec![Pair(address(kind, &key), address(kind, &key))]
        );
    }
}

/// A reading of a baked store the person accepted, for a relay's decision to give.
fn accepted_reading() -> hushrun_build::session::Reading {
    use hushrun_build::baked::{Evidence, Lower, Source, Trust, Untrusted};
    hushrun_build::session::Reading::Current(Lower {
        folder: PathBuf::from("/baked"),
        manifest: Hex32([9; 32]),
        contents: Hex32([7; 32]),
        claim: Trust::Untrusted {
            because: Untrusted::LocalStore,
        },
        source: Source::Store,
        repository: None,
        checks: vec![None],
        parts: Vec::new(),
        evidence: Evidence::Accepted,
        notes: Vec::new(),
        openable: Vec::new(),
        index: None,
    })
}

/// The run of the check `relay` serves now.
fn check_run(relay: &Arc<Relay>) -> Hex32 {
    relay.state().check.as_ref().unwrap().run
}

/// How many of `relay`'s baked store decisions ended.
fn decisions(relay: &Arc<Relay>) -> usize {
    relay
        .decisions_ended
        .load(std::sync::atomic::Ordering::SeqCst)
}

/// Waits until one of `relay`'s baked store decisions ended after `before` did.
fn decision_ended(relay: &Arc<Relay>, before: usize) {
    until("the decision ended", || decisions(relay) > before);
}

// covers: B-63
#[test]
fn a_baked_stores_decision_that_panics_or_gets_no_thread_settles_to_no_store_and_says_so() {
    // ADR 0206: whatever ends the relay's decision on the baked store, a reader that waits for
    // it gets an answer, no store, and the run says why.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    let run = relay
        .decide_lower(|_| panic!("the test's panic: a baked store's decision"))
        .unwrap();
    assert_eq!(
        ask(&relay, Request::Lower { run }),
        Answer::Lower { reading: None }
    );
    let lines = relay.take_lines();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("build: the baked store isn't read in this run")),
        "{lines:?}"
    );
    relay.end_check(&[]);

    // The system gives the decision no thread.
    begin(&relay, &m);
    super::fault::NO_THREAD.with(|no| no.set(true));
    let run = relay
        .decide_lower(|_| super::LowerDecided {
            reading: Some(accepted_reading()),
            ..Default::default()
        })
        .unwrap();
    super::fault::NO_THREAD.with(|no| no.set(false));
    assert_eq!(
        ask(&relay, Request::Lower { run }),
        Answer::Lower { reading: None }
    );
    let lines = relay.take_lines();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("build: the baked store isn't read in this run")),
        "{lines:?}"
    );
    relay.end_check(&[]);

    // A relay that serves no check decides nothing, and says so.
    assert!(
        relay
            .decide_lower(|_| super::LowerDecided::default())
            .is_err()
    );
}

// covers: B-63
#[test]
fn a_baked_stores_decision_that_ends_after_its_check_changes_nothing_of_the_run() {
    // ADR 0206: COMMAND ended while the decision was still asking the backend. What it found is
    // no one's: its folder of its own goes, the store isn't marked replaced, its lookups' failures
    // count for nothing, and nothing is said.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    let scratch = super::baked::Scratch::new(&m.store).unwrap();
    std::fs::write(scratch.path().join("baked-rows"), b"").unwrap();
    let kept = scratch.path().to_path_buf();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let folder = m.session.clone();
    let before = decisions(&relay);
    relay
        .decide_lower(move |_| {
            let _ = wait.recv();
            super::LowerDecided {
                reading: Some(accepted_reading()),
                lines: vec!["build: the baked store: a note".into()],
                folder,
                scratch: Some(scratch),
                replaced: Some((Hex32([9; 32]), Hex32([8; 32]))),
                lookups: vec![super::baked::Looked {
                    addresses: vec![Hex32([1; 32])],
                    answer: Err(super::http::Failure::Unreachable("the test's".into())),
                }],
            }
        })
        .unwrap();
    relay.end_check(&[]);
    go.send(()).unwrap();
    decision_ended(&relay, before);
    assert!(!kept.exists(), "the decision's own folder stayed");
    assert!(!hushrun_build::baked::is_replaced(
        m.store.root(),
        &Hex32([9; 32])
    ));
    assert_eq!(relay.state().failures, 0);
    assert_eq!(relay.take_lines(), Vec::<String>::new());
}

// covers: B-63
#[test]
fn a_question_about_the_baked_store_is_answered_for_its_own_check_alone() {
    // ADR 0206: the relay answers a reader the baked store of the check it names, once decided;
    // another check's question, and one about a decision given up, get no store.
    let fake = FakeBuild::start();
    let m = machine();
    let relay = start(&fake, &m, |_| {});
    begin(&relay, &m);
    let folder = m.session.clone();
    let before = decisions(&relay);
    let run = relay
        .decide_lower(move |_| super::LowerDecided {
            reading: Some(accepted_reading()),
            folder,
            ..Default::default()
        })
        .unwrap();
    decision_ended(&relay, before);
    assert_eq!(
        ask(&relay, Request::Lower { run }),
        Answer::Lower {
            reading: Some(Box::new(accepted_reading()))
        }
    );
    let other = Hex32([0xab; 32]);
    assert_ne!(other, run);
    assert_eq!(
        ask(&relay, Request::Lower { run: other }),
        Answer::Lower { reading: None }
    );
    relay.end_check(&[]);
    // The next check's: its run is another, and the last one's question gets no store.
    begin(&relay, &m);
    assert_ne!(check_run(&relay), run);
    assert_eq!(
        ask(&relay, Request::Lower { run }),
        Answer::Lower { reading: None }
    );
    // A decision given up before any reader could ask (`NotAsked`): no store.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let next = relay
        .decide_lower(move |_| {
            let _ = wait.recv();
            super::LowerDecided {
                reading: Some(accepted_reading()),
                ..Default::default()
            }
        })
        .unwrap();
    relay.cancel_lower(next);
    assert_eq!(
        ask(&relay, Request::Lower { run: next }),
        Answer::Lower { reading: None }
    );
    let before = decisions(&relay);
    go.send(()).unwrap();
    decision_ended(&relay, before);
    assert_eq!(
        ask(&relay, Request::Lower { run: next }),
        Answer::Lower { reading: None }
    );
    relay.end_check(&[]);
}
