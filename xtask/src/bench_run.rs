//! `xtask bench-run`: what `hushrun run NAME -- COMMAND` costs over COMMAND run plainly, against
//! the budget of [the run guide](../../docs/guides/run.md): 100 ms and 5% of the command's own
//! time.
//!
//! For each command (`true`, `sleep 0.25`, `sleep 5`) it runs, interleaved, the command plainly
//! and through the release binary, in each of nine cells: where results go (this machine's
//! directory; the testkit's fake server on the loopback, which waits before each answer; a
//! server that takes a connection and never answers) times what the run finds (`skip`, a pass
//! of this exact code; `dirty`, a file changed since the last commit; `clean`, a new commit).
//! It reports the medians and fails when a cell's median is over the plain median by more than
//! the budget, times `--allow` (a shared runner's noise).
//!
//! Everything it touches is its own: a scratch folder with each cell's repository and cache, a
//! credentials path that names no file, and no backend but the fakes it starts.

use std::fs;
use std::io::Read as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use hushrun_testkit::fake_results::FakeResults;

/// What a wrapped run may cost over the plain one: 100 ms and 5% of the plain time.
fn budget(plain: Duration) -> Duration {
    Duration::from_millis(100) + plain.mul_f64(0.05)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Local,
    Server,
    Blackhole,
}

impl Place {
    const ALL: [Place; 3] = [Place::Local, Place::Server, Place::Blackhole];

    fn name(self) -> &'static str {
        match self {
            Place::Local => "local",
            Place::Server => "server",
            Place::Blackhole => "blackhole",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finds {
    Skip,
    Dirty,
    Clean,
}

impl Finds {
    const ALL: [Finds; 3] = [Finds::Skip, Finds::Dirty, Finds::Clean];

    fn name(self) -> &'static str {
        match self {
            Finds::Skip => "skip",
            Finds::Dirty => "dirty",
            Finds::Clean => "clean",
        }
    }
}

struct Params {
    runs: usize,
    allow: f64,
    delay: Duration,
    files: usize,
    commands: Vec<String>,
    places: Vec<Place>,
    finds: Vec<Finds>,
    check: bool,
    bin: Option<PathBuf>,
    dir: Option<PathBuf>,
}

/// One cell: a repository and a cache of its own, and where its results go.
struct Cell {
    place: Place,
    finds: Finds,
    repo: PathBuf,
    cache: PathBuf,
    backend: Option<String>,
    wrapped: Vec<Duration>,
    /// How many of its wrapped runs ended as the cell means them to: skipped, or ran.
    as_meant: usize,
}

pub fn run(root: &Path, args: &[String]) -> Result<bool> {
    let mut p = Params {
        runs: 15,
        allow: 1.0,
        delay: Duration::from_millis(150),
        files: 300,
        commands: vec!["true".into(), "sleep 0.25".into(), "sleep 5".into()],
        places: Place::ALL.to_vec(),
        finds: Finds::ALL.to_vec(),
        check: true,
        bin: None,
        dir: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().context("missing value");
        match arg.as_str() {
            "--runs" => p.runs = value()?.parse()?,
            "--allow" => p.allow = value()?.parse()?,
            "--delay-ms" => p.delay = Duration::from_millis(value()?.parse()?),
            "--files" => p.files = value()?.parse()?,
            "--command" => {
                let text = value()?.clone();
                p.commands = vec![text];
            }
            "--place" => {
                let name = value()?;
                p.places = vec![
                    *Place::ALL
                        .iter()
                        .find(|place| place.name() == name)
                        .with_context(|| format!("--place {name}: local, server or blackhole"))?,
                ];
            }
            "--finds" => {
                let name = value()?;
                p.finds = vec![
                    *Finds::ALL
                        .iter()
                        .find(|finds| finds.name() == name)
                        .with_context(|| format!("--finds {name}: skip, dirty or clean"))?,
                ];
            }
            "--no-check" => p.check = false,
            "--bin" => p.bin = Some(PathBuf::from(value()?)),
            "--dir" => p.dir = Some(PathBuf::from(value()?)),
            other => bail!("unexpected argument {other:?}"),
        }
    }
    if cfg!(windows) {
        bail!("bench-run starts `true` and `sleep`: run it on Linux or macOS");
    }
    let binary = match &p.bin {
        Some(bin) => bin.clone(),
        None => {
            let status = Command::new("cargo")
                .current_dir(root)
                .args(["build", "--release", "--quiet", "--package", "hushrun"])
                .status()?;
            if !status.success() {
                bail!("cargo build --release failed");
            }
            root.join("target/release/hushrun")
        }
    };
    let base = match &p.dir {
        Some(dir) => dir.clone(),
        None => std::env::temp_dir().join(format!("hushrun-bench-run-{}", std::process::id())),
    };
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("home"))?;

    let fake = FakeResults::start();
    fake.delay(p.delay);
    let blackhole = Blackhole::start()?;
    println!(
        "{} runs a cell, {} files, the server answers after {} ms, {} cores; budget 100 ms + 5%, times {}",
        p.runs,
        p.files,
        p.delay.as_millis(),
        std::thread::available_parallelism().map_or(0, |n| n.get()),
        p.allow,
    );
    println!(
        "{:<11} {:<10} {:<6} {:>9} {:>9} {:>9} {:>9}  ",
        "command", "results", "finds", "plain", "wrapped", "over", "budget"
    );
    let mut within = true;
    for (c, command) in p.commands.iter().enumerate() {
        let words: Vec<&str> = command.split_whitespace().collect();
        let mut cells = Vec::new();
        for &place in &p.places {
            for &finds in &p.finds {
                let dir = base.join(format!("{c}-{}-{}", place.name(), finds.name()));
                let repo = dir.join("repo");
                make_repo(&base, &repo, p.files)?;
                cells.push(Cell {
                    place,
                    finds,
                    repo,
                    cache: dir.join("cache"),
                    backend: match place {
                        Place::Local => None,
                        Place::Server => Some(fake.url()),
                        Place::Blackhole => Some(blackhole.url()),
                    },
                    wrapped: Vec::new(),
                    as_meant: 0,
                });
            }
        }
        // A pass to skip on, and a first run everywhere, so no cell measures a cold cache.
        for cell in &mut cells {
            let (_, said) = wrapped(&binary, &base, cell, &words)?;
            if cell.finds == Finds::Skip && cell.place == Place::Server {
                let until = Instant::now() + Duration::from_secs(15);
                while !fake
                    .recorded()
                    .iter()
                    .any(|r| r["result"] == "pass" && r["command"][0] == words[0])
                {
                    if Instant::now() > until {
                        bail!("the fake server never got the pass to skip on: {said}");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        let mut plain = Vec::new();
        for n in 0..p.runs {
            let clock = Instant::now();
            let status = Command::new(words[0])
                .args(&words[1..])
                .current_dir(&cells[0].repo)
                .status()?;
            plain.push(clock.elapsed());
            if !status.success() {
                bail!("{command} failed");
            }
            for cell in &mut cells {
                match cell.finds {
                    Finds::Skip => {}
                    Finds::Dirty => {
                        fs::write(cell.repo.join("src/f0.txt"), format!("dirty {n}\n"))?
                    }
                    Finds::Clean => {
                        fs::write(cell.repo.join("src/f0.txt"), format!("clean {n}\n"))?;
                        git(&base, &cell.repo, &["commit", "-qam", "next"])?;
                    }
                }
                let (took, said) = wrapped(&binary, &base, cell, &words)?;
                cell.wrapped.push(took);
                let skipped = said.contains(" skipped: ");
                // A pass skips wherever results go: one that waits for a server out of reach
                // answers on this machine (C-143).
                let meant = cell.finds == Finds::Skip;
                if skipped == meant {
                    cell.as_meant += 1;
                }
            }
        }
        let plain = median(&mut plain);
        for cell in &mut cells {
            let median = median(&mut cell.wrapped);
            let over = median.as_secs_f64() - plain.as_secs_f64();
            let budget = budget(plain).mul_f64(p.allow);
            let ok = over <= budget.as_secs_f64();
            let odd = if cell.as_meant == p.runs {
                String::new()
            } else {
                format!(
                    " ({} of {} runs ended as the cell means)",
                    cell.as_meant, p.runs
                )
            };
            println!(
                "{:<11} {:<10} {:<6} {:>9} {:>9} {:>9} {:>9}  {}{odd}",
                command,
                cell.place.name(),
                cell.finds.name(),
                ms(plain.as_secs_f64()),
                ms(median.as_secs_f64()),
                ms(over),
                ms(budget.as_secs_f64()),
                if ok { "ok" } else { "OVER" },
            );
            within &= ok;
        }
    }
    let _ = fs::remove_dir_all(&base);
    Ok(within || !p.check)
}

fn ms(seconds: f64) -> String {
    format!("{:.0} ms", seconds * 1000.0)
}

fn median(times: &mut [Duration]) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// One `hushrun run bench -- COMMAND` in the cell's repository: how long it took, and what
/// hushrun said.
fn wrapped(binary: &Path, base: &Path, cell: &Cell, words: &[&str]) -> Result<(Duration, String)> {
    let mut cmd = Command::new(binary);
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", base.join("home"))
        .env("HUSHRUN_CACHE_DIR", &cell.cache)
        // A path that names no file, in a folder that holds nothing: nobody is signed in.
        .env("HUSHRUN_CREDENTIALS", base.join("home/none/credentials.json"))
        .env("HUSHRUN_BUILD", "off")
        .env("HUSHRUN_NO_UPDATE_CHECK", "1")
        .current_dir(&cell.repo)
        .args(["run", "bench", "--"])
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(backend) = &cell.backend {
        cmd.env("HUSHRUN_BACKEND", backend)
            .env("HUSHRUN_TOKEN", FakeResults::SESSION_TOKEN);
    }
    let clock = Instant::now();
    let mut child = cmd.spawn().context("starting hushrun")?;
    let status = child.wait()?;
    let took = clock.elapsed();
    // Whatever the run left behind it holds none of its pipes: reading after the wait ends.
    let mut said = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        stderr.read_to_string(&mut said)?;
    }
    if !status.success() {
        bail!("hushrun run failed: {said}");
    }
    Ok((took, said))
}

fn git(base: &Path, repo: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .current_dir(repo)
        .env("HOME", base.join("home"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=bench",
            "-c",
            "user.email=bench@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("git {} failed", args.join(" "));
    }
    Ok(())
}

fn make_repo(base: &Path, repo: &Path, files: usize) -> Result<()> {
    fs::create_dir_all(repo.join("src"))?;
    for n in 0..files {
        fs::write(
            repo.join(format!("src/f{n}.txt")),
            format!("file {n}\n").repeat(40),
        )?;
    }
    git(base, repo, &["init", "-q", "-b", "main"])?;
    git(base, repo, &["add", "-A"])?;
    git(base, repo, &["commit", "-qm", "first"])
}

/// A server that takes each connection and never answers it.
struct Blackhole {
    port: u16,
}

impl Blackhole {
    fn start() -> Result<Blackhole> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream);
            }
        });
        Ok(Blackhole { port })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/o/acme", self.port)
    }
}
