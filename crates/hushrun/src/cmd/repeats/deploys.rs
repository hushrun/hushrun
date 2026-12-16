//! Part of `hushrun repeats` (C-211): what deploys or publishes, which is never counted. A deploy
//! that runs again on the same files isn't work hushrun would skip: it changes the world outside
//! the code, and its people mean it to run. The table of checks (`setup/checks.rs`) has no row
//! for any of these, so without this table they would only read as "not recognized"; with it, a
//! job that deploys says so, and none of its steps count, its checks included (C-211: a job with
//! an `environment:`, or whose steps deploy or publish).
//!
//! Two tables, each row with an example the tests run: [`ACTIONS`], the actions that deploy or
//! publish, and [`COMMANDS`], the commands. A package manager's script named `deploy…`,
//! `publish…` or `release…` deploys too ([`command`]). Adding a tool is adding a row.

#![allow(dead_code)] // Until mod.rs's run calls it.

use serde_json::{Map, Value};

use crate::cmd::setup::{checks, manager, scripts};

/// An action that deploys or publishes.
#[derive(Debug, Clone, Copy)]
pub struct Action {
    /// `owner/name`, or `owner/name/path`, in any case; a last `*` stands for any rest, as in
    /// `google-github-actions/deploy-*`. A row without `*` matches only that action, not one
    /// under its path: `superfly/flyctl-actions/setup-flyctl` only installs flyctl.
    pub uses: &'static str,
    /// It deploys only when this input has this value (`push: true`); an expression counts, since
    /// it may. `None`: always.
    pub when: Option<(&'static str, &'static str)>,
    /// A `uses:` it matches, which the tests read.
    pub example: &'static str,
}

const fn deploy(uses: &'static str, example: &'static str) -> Action {
    Action {
        uses,
        when: None,
        example,
    }
}

const fn deploy_when(
    uses: &'static str,
    input: &'static str,
    value: &'static str,
    example: &'static str,
) -> Action {
    Action {
        uses,
        when: Some((input, value)),
        example,
    }
}

/// The actions that deploy or publish.
pub const ACTIONS: &[Action] = &[
    // GitHub Pages and releases.
    deploy("actions/deploy-pages", "actions/deploy-pages@v4"),
    deploy(
        "peaceiris/actions-gh-pages",
        "peaceiris/actions-gh-pages@v4",
    ),
    deploy(
        "JamesIves/github-pages-deploy-action",
        "JamesIves/github-pages-deploy-action@v4",
    ),
    deploy(
        "softprops/action-gh-release",
        "softprops/action-gh-release@v2",
    ),
    deploy("ncipollo/release-action", "ncipollo/release-action@v1"),
    deploy("actions/create-release", "actions/create-release@v1"),
    deploy(
        "actions/upload-release-asset",
        "actions/upload-release-asset@v1",
    ),
    deploy(
        "svenstaro/upload-release-action",
        "svenstaro/upload-release-action@v2",
    ),
    deploy(
        "googleapis/release-please-action",
        "googleapis/release-please-action@v4",
    ),
    deploy(
        "goreleaser/goreleaser-action",
        "goreleaser/goreleaser-action@v6",
    ),
    deploy(
        "taiki-e/upload-rust-binary-action",
        "taiki-e/upload-rust-binary-action@v1",
    ),
    deploy(
        "taiki-e/create-gh-release-action",
        "taiki-e/create-gh-release-action@v1",
    ),
    deploy(
        "helm/chart-releaser-action",
        "helm/chart-releaser-action@v1",
    ),
    // Packages and images.
    deploy_when(
        "docker/build-push-action",
        "push",
        "true",
        "docker/build-push-action@v6",
    ),
    deploy_when(
        "docker/bake-action",
        "push",
        "true",
        "docker/bake-action@v5",
    ),
    deploy(
        "pypa/gh-action-pypi-publish",
        "pypa/gh-action-pypi-publish@release/v1",
    ),
    deploy("JS-DevTools/npm-publish", "JS-DevTools/npm-publish@v3"),
    deploy("katyo/publish-crates", "katyo/publish-crates@v2"),
    deploy_when("changesets/action", "publish", "*", "changesets/action@v1"),
    // Clouds.
    deploy(
        "aws-actions/amazon-ecs-deploy-task-definition",
        "aws-actions/amazon-ecs-deploy-task-definition@v2",
    ),
    deploy(
        "aws-actions/aws-cloudformation-github-deploy",
        "aws-actions/aws-cloudformation-github-deploy@v1",
    ),
    deploy("azure/webapps-deploy", "azure/webapps-deploy@v3"),
    deploy("azure/functions-action", "Azure/functions-action@v1"),
    deploy(
        "azure/static-web-apps-deploy",
        "Azure/static-web-apps-deploy@v1",
    ),
    deploy("azure/k8s-deploy", "Azure/k8s-deploy@v5"),
    deploy(
        "google-github-actions/deploy-*",
        "google-github-actions/deploy-cloudrun@v2",
    ),
    deploy(
        "cloudflare/wrangler-action",
        "cloudflare/wrangler-action@v3",
    ),
    deploy("cloudflare/pages-action", "cloudflare/pages-action@v1"),
    deploy("amondnet/vercel-action", "amondnet/vercel-action@v25"),
    deploy("superfly/flyctl-actions", "superfly/flyctl-actions@1.5"),
    deploy(
        "FirebaseExtended/action-hosting-deploy",
        "FirebaseExtended/action-hosting-deploy@v0",
    ),
    deploy(
        "akhileshns/heroku-deploy",
        "akhileshns/heroku-deploy@v3.13.15",
    ),
    deploy_when("pulumi/actions", "command", "up", "pulumi/actions@v6"),
];

/// A command that deploys or publishes.
#[derive(Debug, Clone, Copy)]
pub struct Command {
    /// The program, `|` between the ways to write it, as its file's name (`./gradlew` is
    /// `gradlew`).
    pub program: &'static str,
    /// What follows it, `|` between alternatives, a last `*` for any rest of a word: the first
    /// words that aren't options, in order; or, when `anywhere`, in order among all its words, as
    /// a build tool's tasks (`mvn -B clean deploy`) and options with values (`kubectl -n prod
    /// apply`) have them.
    pub words: &'static [&'static str],
    pub anywhere: bool,
    /// A word it must also have; empty for none.
    pub has: &'static str,
    /// A command it matches, which the tests read.
    pub example: &'static str,
}

const fn first(
    program: &'static str,
    words: &'static [&'static str],
    example: &'static str,
) -> Command {
    Command {
        program,
        words,
        anywhere: false,
        has: "",
        example,
    }
}

const fn anywhere(
    program: &'static str,
    words: &'static [&'static str],
    example: &'static str,
) -> Command {
    Command {
        program,
        words,
        anywhere: true,
        has: "",
        example,
    }
}

/// The commands that deploy or publish.
pub const COMMANDS: &[Command] = &[
    // Packages.
    first("npm|pnpm|bun", &["publish"], "npm publish --access public"),
    first("yarn", &["publish"], "yarn publish"),
    first("yarn", &["npm", "publish"], "yarn npm publish"),
    first("cargo", &["publish"], "cargo publish -p hushrun-core"),
    first("twine", &["upload"], "twine upload dist/*"),
    first("gem", &["push"], "gem push pkg/x.gem"),
    first(
        "poetry|uv|hatch|flit|pdm",
        &["publish"],
        "poetry publish --build",
    ),
    first("maturin", &["publish|upload"], "maturin publish"),
    first("dotnet", &["nuget", "push"], "dotnet nuget push x.nupkg"),
    first("nuget", &["push"], "nuget push x.nupkg"),
    first("mix", &["hex.publish"], "mix hex.publish --yes"),
    first("pod", &["trunk", "push"], "pod trunk push X.podspec"),
    first("vsce|ovsx", &["publish"], "vsce publish"),
    first("jsr", &["publish"], "jsr publish"),
    first("deno", &["publish"], "deno publish"),
    first("lerna", &["publish"], "lerna publish from-package"),
    first("changeset", &["publish"], "changeset publish"),
    first("semantic-release", &[], "semantic-release"),
    anywhere("mvn|mvnw", &["deploy|deploy:deploy"], "mvn -B clean deploy"),
    anywhere(
        "gradle|gradlew",
        &["publish*"],
        "./gradlew publishToMavenCentral",
    ),
    // Images and charts.
    first("docker|podman", &["push"], "docker push ghcr.io/x/y:1"),
    first(
        "docker|podman",
        &["image|manifest", "push"],
        "docker manifest push x",
    ),
    Command {
        program: "docker",
        words: &["build|buildx"],
        anywhere: false,
        has: "--push",
        example: "docker buildx build --push -t x .",
    },
    first("helm", &["push"], "helm push chart.tgz oci://x"),
    anywhere(
        "helm",
        &["upgrade|install"],
        "helm upgrade --install x ./chart",
    ),
    // Infrastructure and hosting.
    anywhere(
        "kubectl",
        &["apply|rollout|replace|create|patch|set|delete"],
        "kubectl -n prod apply -f k8s/",
    ),
    first(
        "terraform|tofu",
        &["apply|destroy"],
        "terraform apply -auto-approve",
    ),
    first("pulumi", &["up|destroy"], "pulumi up --yes"),
    first("cdk", &["deploy"], "cdk deploy --all"),
    first("sam", &["deploy"], "sam deploy"),
    first("serverless|sls", &["deploy"], "serverless deploy"),
    first("firebase", &["deploy"], "firebase deploy --only hosting"),
    anywhere("gcloud", &["deploy"], "gcloud run deploy api --image x"),
    anywhere("az", &["deploy"], "az webapp deploy --src-path x.zip"),
    anywhere(
        "aws",
        &["s3", "sync|cp|mv"],
        "aws s3 sync ./out s3://bucket",
    ),
    anywhere(
        "aws",
        &["update-service|update-function-code|deploy|create-deployment"],
        "aws ecs update-service --force-new-deployment",
    ),
    first("vercel", &["deploy"], "vercel deploy --prod"),
    Command {
        program: "vercel",
        words: &[],
        anywhere: false,
        has: "--prod",
        example: "vercel --prod",
    },
    first("netlify", &["deploy"], "netlify deploy --prod"),
    first("wrangler", &["deploy|publish"], "wrangler deploy"),
    first(
        "wrangler",
        &["pages", "deploy|publish"],
        "wrangler pages deploy dist",
    ),
    first("flyctl|fly", &["deploy"], "flyctl deploy --remote-only"),
    first(
        "heroku",
        &["container:push|container:release|releases:*"],
        "heroku container:release web",
    ),
    // Releases, and what pushes commits.
    first(
        "gh",
        &["release", "create|upload|edit"],
        "gh release create v1.0.0",
    ),
    first("goreleaser", &["release"], "goreleaser release --clean"),
    first("git", &["push"], "git push origin gh-pages"),
];

/// Words that ask a publish to only show what it would do.
const DRY_RUN: &[&str] = &["--dry-run", "--dryrun", "--dry", "--snapshot"];

/// What a package manager's script deploys under: `deploy`, `publish`, `release` and any name that
/// starts with one.
const SCRIPTS: &[&str] = &["deploy", "publish", "release"];

/// Why the action `uses` deploys or publishes, given its `with:`; `None` when the table doesn't
/// say it does.
pub fn action(uses: &str, with: Option<&Map<String, Value>>) -> Option<String> {
    let name = uses.trim().split('@').next().unwrap_or_default();
    let row = ACTIONS.iter().find(|row| matches_action(row.uses, name))?;
    if let Some((input, value)) = row.when {
        let given = with.and_then(|with| with.get(input))?;
        let deploys = match given {
            Value::Bool(b) => value == "*" || b.to_string() == value,
            Value::String(text) if text.contains("${{") => true,
            Value::String(text) => value == "*" || text.eq_ignore_ascii_case(value),
            Value::Null => false,
            _ => value == "*",
        };
        if !deploys {
            return None;
        }
    }
    Some(format!("deploys: {name}"))
}

fn matches_action(row: &str, name: &str) -> bool {
    match row.strip_suffix('*') {
        Some(start) => name
            .get(..start.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(start)),
        None => name.eq_ignore_ascii_case(row),
    }
}

/// Why the command `words` deploys or publishes; `None` when the tables don't say it does. What
/// starts a program (`sudo`, `npx`, `uv run`, `python -m`) and variables set in front of it are
/// read past. A dry run publishes nothing.
pub fn command(words: &[&str]) -> Option<String> {
    let mut words: Vec<&str> = words
        .iter()
        .copied()
        .skip_while(|word| scripts::assignment(word))
        .collect();
    while matches!(words.first(), Some(&("sudo" | "env" | "time" | "exec"))) {
        words.remove(0);
        while words
            .first()
            .is_some_and(|word| word.starts_with('-') || scripts::assignment(word))
        {
            words.remove(0);
        }
    }
    let words = checks::without_launchers(&words);
    if words.iter().any(|word| DRY_RUN.contains(word)) {
        return None;
    }
    let (program, rest) = words.split_first()?;
    let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let file = file.strip_suffix(".bat").unwrap_or(file);
    let text = || format!("deploys: {}", super::mapping::short(&words.join(" ")));
    if let Some(script) = manager::script_of(words)
        && SCRIPTS.iter().any(|name| script.starts_with(name))
    {
        return Some(text());
    }
    COMMANDS
        .iter()
        .any(|row| row_matches(row, file, rest))
        .then(text)
}

fn row_matches(row: &Command, program: &str, rest: &[&str]) -> bool {
    if !row.program.split('|').any(|name| name == program) {
        return false;
    }
    if !row.has.is_empty() && !rest.contains(&row.has) {
        return false;
    }
    let mut candidates: Box<dyn Iterator<Item = &&str>> = match row.anywhere {
        true => Box::new(rest.iter()),
        false => Box::new(rest.iter().filter(|word| !word.starts_with('-'))),
    };
    for wanted in row.words {
        let found = match row.anywhere {
            true => candidates.any(|word| one_of(wanted, word)),
            false => candidates.next().is_some_and(|word| one_of(wanted, word)),
        };
        if !found {
            return false;
        }
    }
    true
}

/// Whether `word` is one of `alternatives`, `|` between them, a last `*` for any rest.
fn one_of(alternatives: &str, word: &str) -> bool {
    alternatives
        .split('|')
        .any(|alternative| match alternative.strip_suffix('*') {
            Some(start) => word.starts_with(start),
            None => word == alternative,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(command: &str) -> Vec<&str> {
        command.split_whitespace().collect()
    }

    // covers: C-211
    #[test]
    fn every_action_row_matches_its_example() {
        for row in ACTIONS {
            let with: Option<Map<String, Value>> = row.when.map(|(input, value)| {
                let value = match value {
                    "*" => Value::String("pnpm release".into()),
                    "true" => Value::Bool(true),
                    other => Value::String(other.into()),
                };
                Map::from_iter([(input.to_string(), value)])
            });
            assert!(
                action(row.example, with.as_ref()).is_some(),
                "{} doesn't match its row",
                row.example
            );
        }
    }

    // covers: C-211
    #[test]
    fn every_command_row_matches_its_example() {
        for row in COMMANDS {
            assert!(
                command(&words(row.example)).is_some(),
                "{} doesn't match its row",
                row.example
            );
        }
    }

    // covers: C-211
    #[test]
    fn an_action_deploys_only_as_its_row_says() {
        // Only pushing images deploys; an expression may push.
        let push = |value: Value| Map::from_iter([("push".to_string(), value)]);
        let uses = "docker/build-push-action@v6";
        assert!(action(uses, None).is_none());
        assert!(action(uses, Some(&push(Value::Bool(false)))).is_none());
        assert!(action(uses, Some(&push(Value::Bool(true)))).is_some());
        let expression = Value::String("${{ github.event_name != 'pull_request' }}".into());
        assert!(action(uses, Some(&push(expression))).is_some());
        // Any case, a path under a prefix row, but not under an exact row.
        assert!(action("Peaceiris/Actions-GH-Pages@v3", None).is_some());
        assert!(action("google-github-actions/deploy-appengine@v2", None).is_some());
        assert!(action("google-github-actions/auth@v2", None).is_none());
        assert!(action("superfly/flyctl-actions/setup-flyctl@master", None).is_none());
        assert!(action("actions/checkout@v4", None).is_none());
        assert_eq!(
            action("actions/deploy-pages@v4", None).as_deref(),
            Some("deploys: actions/deploy-pages")
        );
    }

    // covers: C-211
    #[test]
    fn a_command_deploys_past_what_starts_it_and_not_on_a_dry_run() {
        for deploys in [
            "sudo docker push x",
            "NODE_AUTH_TOKEN=x npm publish",
            "npx wrangler deploy",
            "python -m twine upload dist/*",
            "uv run twine upload dist/*",
            "./gradlew --no-daemon publish",
            "./mvnw -B deploy -DskipTests",
            "kubectl --context prod rollout restart deploy/api",
            "npm run deploy:prod",
            "pnpm release",
            "yarn run publish-docs",
        ] {
            assert!(command(&words(deploys)).is_some(), "{deploys}");
        }
        for not in [
            "cargo publish --dry-run",
            "npm publish --dry-run",
            "cargo test publish",
            "docker build -t x .",
            "docker run x",
            "kubectl get pods",
            "helm lint ./chart",
            "terraform plan",
            "gh pr view",
            "npm test",
            "git fetch origin",
            "aws s3 ls",
            "mvn -B verify",
            "./gradlew test",
        ] {
            assert!(command(&words(not)).is_none(), "{not}");
        }
    }
}
