"""The scorer's own tests: what score.py's assertions accept and refuse, on fixtures shaped like the
corpus's files. `cargo xtask corpus` runs them before it fetches anything.

Usage: python3 -I test_score.py
"""
import difflib
import json
import sys
import tempfile
import unittest
from pathlib import Path

# The harness never writes into the source tree.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import score  # noqa: E402


def a5(before: str, after: str, path: str = "actioncable/package.json"):
    """A5's problems for an edit that turns `path` from `before` into `after`, as init's plan holds
    it: a unified diff `git apply` reads."""
    diff = "".join(difflib.unified_diff(before.splitlines(keepends=True),
                                        after.splitlines(keepends=True),
                                        f"a/{path}", f"b/{path}"))
    with tempfile.TemporaryDirectory(prefix="corpus-test-") as checkout:
        target = Path(checkout) / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(before, encoding="utf-8")
        return score.check_edits(Path(checkout), {"edits": [{"path": path, "diff": diff}]})


def package(scripts: dict) -> str:
    return json.dumps({"name": "@rails/actioncable", "version": "8.2.0-alpha",
                       "devDependencies": {"rollup": "^2.35.1"}, "scripts": scripts},
                      indent=2) + "\n"


# rails/rails' actioncable/package.json at the corpus's commit, its scripts as they are: a
# `pretest` that builds what `test` reads, which npm runs.
ACTIONCABLE = {
    "prebuild": "yarn lint && bundle exec rake assets:codegen",
    "build": "rollup --config rollup.config.js",
    "lint": "eslint app/javascript",
    "prepublishOnly": "rm -rf src && cp -R app/javascript/action_cable src",
    "pretest": "bundle exec rake assets:codegen && rollup --config rollup.config.test.js",
    "test": "node test/javascript/run_web_test_runner.mjs",
}
TEST = "node test/javascript/run_web_test_runner.mjs"
# What init 0.25.1 makes of them there, word for word.
CHECKED = f"bundle exec rake assets:codegen && rollup --config rollup.config.test.js && {TEST}"
INIT = {"lint": "hushrun run --scope code -- eslint app/javascript", "pretest": None,
        "test:checked": CHECKED, "test": "hushrun run --scope code test -- npm run test:checked"}


def moved(scripts: dict, **changes) -> dict:
    """`scripts` with init's edits: each key in `changes` set, or removed when its value is None,
    in place, else added after the others."""
    out = dict(scripts)
    for key, value in changes.items():
        if value is None:
            out.pop(key, None)
        else:
            out[key] = value
    return out


class PrePostScripts(unittest.TestCase):
    """[ADR 0179] init moves a wrapped script's pre and post scripts into X:checked, which the
    check runs, and A5 takes that exact move and nothing looser."""

    def test_a_pre_script_moved_into_the_check_keeps_the_file(self):
        self.assertEqual(a5(package(ACTIONCABLE), package(moved(ACTIONCABLE, **INIT))), [])

    def test_a_post_script_and_a_pre_script_move_with_npm_and_vitest_run(self):
        before = {"pretypecheck": "pnpm run gen", "typecheck": "tsc --noEmit",
                  "test": "vitest", "posttest": "node scripts/report.js", "lint": "eslint ."}
        after = moved(before, pretypecheck=None, posttest=None, **{
            "typecheck:checked": "pnpm run gen && tsc --noEmit",
            "typecheck": "hushrun run typecheck -- pnpm run typecheck:checked",
            "test:checked": "vitest run && node scripts/report.js",
            "test": "hushrun run test -- npm run test:checked",
            "lint": "hushrun run lint -- eslint .",
        })
        self.assertEqual(a5(package(before), package(after), "package.json"), [])

    def test_a_script_wrapped_already_keeps_its_name(self):
        before = {"prelint": "node gen.js", "lint": "hushrun run web-lint -- eslint .",
                  "postlint": "echo done"}
        good = moved(before, prelint=None, postlint=None, **{
            "lint:checked": "node gen.js && eslint . && echo done",
            "lint": "hushrun run web-lint -- npm run lint:checked"})
        self.assertEqual(a5(package(before), package(good), "package.json"), [])
        renamed = dict(good, lint="hushrun run lint -- npm run lint:checked")
        self.assertEqual(a5(package(before), package(renamed), "package.json"),
                         ["package.json: scripts.prelint changed beyond hushrun run",
                          "package.json: scripts.lint changed beyond hushrun run",
                          "package.json: scripts.postlint changed beyond hushrun run"])

    def test_anything_beyond_the_exact_move_still_fails(self):
        checked, good = CHECKED, INIT
        broken = {
            # The check's own command changed.
            "own command": dict(good, **{"test:checked": checked + " --ci"}),
            # A hushrun run left inside the script the check runs.
            "run inside": dict(good, **{"test:checked": checked.replace(TEST, f"hushrun run -- {TEST}")}),
            # The pre script's command changed, or left out.
            "pre command": dict(good, **{"test:checked": checked.replace("rollup.config.test", "rollup.config")}),
            "pre left out": dict(good, **{"test:checked": TEST}),
            # The pre script after the check, not before.
            "order": dict(good, **{"test:checked": f"{TEST} && bundle exec rake assets:codegen && "
                                                   "rollup --config rollup.config.test.js"}),
            # The check runs something other than its X:checked, through no package manager, or
            # through a shell.
            "other script": dict(good, test="hushrun run --scope code test -- npm run build"),
            "no manager": dict(good, test=f"hushrun run --scope code test -- {TEST}"),
            "sh -c": dict(good, test=f"hushrun run test -- sh -c '{checked}'"),
        }
        for why, change in broken.items():
            with self.subTest(why):
                after = moved(ACTIONCABLE, **change)
                # No move: pretest went, and nothing init writes took its place.
                self.assertIn("actioncable/package.json: scripts.pretest changed beyond hushrun run",
                              a5(package(ACTIONCABLE), package(after)))
        # The pre script kept beside its move, as well as moved.
        after = moved(ACTIONCABLE, **dict(good, pretest=ACTIONCABLE["pretest"]))
        self.assertIn("actioncable/package.json: scripts.test changed beyond hushrun run",
                      a5(package(ACTIONCABLE), package(after)))
        # The pre script gone with nothing in its place.
        after = moved(ACTIONCABLE, pretest=None, test=f"hushrun run --scope code test -- {TEST}")
        self.assertEqual(a5(package(ACTIONCABLE), package(after)),
                         ["actioncable/package.json: scripts.pretest changed beyond hushrun run"])

    def test_a_checked_script_there_already_is_no_move(self):
        before = dict(ACTIONCABLE, **{"test:checked": TEST})
        after = moved(before, **INIT)
        problems = a5(package(before), package(after))
        self.assertIn("actioncable/package.json: scripts.test changed beyond hushrun run", problems)
        self.assertIn("actioncable/package.json: scripts.test:checked changed beyond hushrun run",
                      problems)


if __name__ == "__main__":
    unittest.main()
