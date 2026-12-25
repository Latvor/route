"""Exercise Route's policy and hook against disposable Windows Git repositories."""

import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest

SOURCE = Path(__file__).resolve().parents[1]
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
BASELINE = "semantic-baseline.json"


@unittest.skipUnless(sys.platform == "win32", "native Windows verification")
class VerificationTests(unittest.TestCase):
    def setUp(self):
        scratch = os.environ.get("ROUTE_VERIFY_SCRATCH")
        if not scratch or not Path(scratch).is_dir():
            self.fail("set ROUTE_VERIFY_SCRATCH to an existing private directory")
        self.directory = Path(tempfile.mkdtemp(prefix="rf-", dir=scratch))
        self.root = self.directory / "client"
        self.root.mkdir()
        self.remote = self.directory / "receiver.git"
        self.env = {**os.environ, "ROUTE_VERIFY_SCRATCH": str(self.directory)}
        for name in ("GIT_DIR", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY",
                     "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_PREFIX"):
            self.env.pop(name, None)
        self.env.pop("GIT_WORK_TREE", None)
        self.git("init", "--quiet", "--initial-branch=main")
        self.git("config", "user.name", "Route Fixture")
        self.git("config", "user.email", "route-fixture@example.com")
        self.git("config", "core.autocrlf", "false")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "core.hooksPath", ".git/hooks")
        self.git("init", "--quiet", "--bare", str(self.remote))
        self.git("remote", "add", "origin", self.remote.as_posix())
        self.put(".gitignore", "/target/\n")
        self.put("Cargo.toml", '[package]\nname = "route-gate-fixture"\nversion = "0.1.0"\nedition = "2024"\n')
        self.put("Cargo.lock", 'version = 4\n\n[[package]]\nname = "route-gate-fixture"\nversion = "0.1.0"\n')
        self.put("src/lib.rs", "#[test]\nfn runs() { assert_eq!(2 + 2, 4); }\n")
        for name in (BASELINE, "semantic-profile.json", "tools/verify.py", "tools/verify-policy.ps1"):
            # Use Git's baseline bytes. The live checkout may have CRLF conversion enabled.
            if name == BASELINE:
                result = subprocess.run(
                    ["git", "show", f"HEAD:{name}"], cwd=SOURCE, stdout=subprocess.PIPE,
                    check=True, creationflags=NO_WINDOW,
                )
                self.put(name, result.stdout)
                continue
            self.put(name, (SOURCE / name).read_bytes())
        self.first = self.commit("initial fixture")

    def put(self, path, value):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(value.encode() if isinstance(value, str) else value)

    def run_command(self, args, *, wanted=None):
        result = subprocess.run(
            args, cwd=self.root, env=self.env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace", creationflags=NO_WINDOW,
        )
        if wanted is None:
            self.assertEqual(result.returncode, 0, result.stdout)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(wanted, result.stdout)
        return result.stdout

    def screen(self):
        location = os.environ.get("ROUTE_VERIFY_SCREEN")
        screen = location and shutil.which(location)
        self.assertTrue(screen, "set ROUTE_VERIFY_SCREEN to the screen executable")
        return screen

    def git(self, *args, wanted=None):
        if args[0] == "push":
            self.run_command([self.screen(), "check", "--repo", str(self.root), "--ref", "main", "--all"])
        return self.run_command(["git", *args], wanted=wanted).strip()

    def commit(self, message):
        self.git("add", "--all")
        self.git("commit", "--quiet", "-m", message)
        return self.git("rev-parse", "HEAD")

    def route(self, *args, wanted=None):
        return self.run_command(["python3.15.exe", "-B", "tools/verify.py", *args], wanted=wanted)

    def policy(self, *, wanted=None):
        return self.run_command(
            ["pwsh", "-NoProfile", "-NonInteractive", "-File", "tools/verify-policy.ps1"],
            wanted=wanted,
        )

    def captured_hook(self):
        return (self.root / ".git" / "hook-stdin").read_bytes().splitlines()

    def test_invalid_inputs(self):
        import verify
        with self.assertRaises(ValueError):
            list(verify.outgoing_tuples(b"broken tuple"))
        for log in (b"", b"test result: ok. 1 passed; 0 failed; 0 ignored"):
            with self.assertRaises(ValueError):
                verify.identities(log)

    def test_measurement_requires_explicit_success(self):
        import verify

        report = {
            "commit": "expected", "producer": {"binary_sha256": "digest"},
            "passed": True, "budget_violations": [], "summary": {"scc_count": 0},
        }

        def measure(**changes):
            return verify.measurement(json.dumps(report | changes).encode(), "expected", "digest")

        self.assertEqual(measure(), report["summary"])
        for change in (
            {"commit": "other"}, {"producer": {"binary_sha256": "other"}},
            {"passed": False}, {"passed": "false"}, {"passed": 1},
            {"budget_violations": ["over budget"]},
            {"budget_violations": None}, {"budget_violations": {}},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                measure(**change)

    def test_identities_require_scalar_tokens(self):
        import verify

        scalar = "value::tests::scalar_tokens_keep_strict_json_admission"
        remaining = verify.REQUIRED - {scalar}

        def log(names):
            lines = [f"test {name} ... ok" for name in sorted(names, reverse=True)]
            lines.append(
                f"test result: ok. {len(lines)} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
            )
            return ("\n".join(lines) + "\n").encode("utf-8")

        for names in (remaining, remaining | {"unrelated_test"}):
            with self.assertRaises(ValueError):
                verify.identities(log(names))
            complete = names | {scalar}
            self.assertEqual(verify.identities(log(complete)), sorted(complete))

    def test_static_gates(self):
        self.policy()
        # A prohibited embedded-database dependency stops the policy step.
        prohibited_package = "ru" + "sql" + "ite"
        self.put("nested/Cargo.lock", f'# policy fixture\nname = "{prohibited_package}"\n')
        self.policy(wanted=prohibited_package)
        (self.root / "nested" / "Cargo.lock").unlink()

        profile_path = self.root / "semantic-profile.json"
        original = profile_path.read_bytes()
        profile = json.loads(original)
        profile["allowed_edges"].append({"from": "cli", "to": "undefined"})
        self.put("semantic-profile.json", json.dumps(profile))
        self.policy(wanted="references an undeclared layer")
        profile["extra"] = True
        self.put("semantic-profile.json", json.dumps(profile))
        self.policy(wanted="Unknown top-level key")
        self.put("semantic-profile.json", original)

        baseline = json.loads((self.root / BASELINE).read_bytes())
        baseline["summary"]["top_hotspot_score"] = profile["budgets"]["max_hotspot_score"]
        self.put(BASELINE, json.dumps(baseline))
        self.policy()
        baseline["summary"]["scc_count"] = 1
        self.put(BASELINE, json.dumps(baseline))
        self.policy(wanted="exceeds budget")
        baseline["summary"]["scc_count"] = 0
        self.put(BASELINE, json.dumps(baseline))
        self.policy()
        self.commit("changed baseline fixture")
        self.route("verify", wanted="baseline changed")

    def test_disposable_pushes(self):
        # Build a disposable native package with the real integration witnesses.
        for name in ("Cargo.lock", "Cargo.toml"):
            self.put(name, (SOURCE / name).read_bytes())
        for folder in ("src", "examples", "tests"):
            for path in (SOURCE / folder).rglob("*.rs"):
                self.put(path.relative_to(SOURCE), path.read_bytes())
        self.first = self.commit("native route fixture")
        # Capture exactly what the incumbent receives, then run the installed
        # screen with that unmodified stream and the original arguments.
        screen = shlex.quote(Path(self.screen()).as_posix())
        original = (
            '#!/bin/sh\nprintf "%s\\n" "$@" > .git/hook-args\n'
            'tee .git/hook-stdin | ' + screen + ' hook "$@"\n'
        )
        self.put(".git/hooks/pre-push", original)
        self.put(".git/hooks/post-commit", "#!/bin/sh\nexit 0\n")
        self.route("install-hook")
        self.route("install-hook")
        hooks = self.root / ".git" / "hooks"
        self.assertEqual((hooks / "pre-push.route-original").read_text(), original)
        self.assertEqual((hooks / "post-commit").read_text(), "#!/bin/sh\nexit 0\n")

        self.git("push", "origin", "main", wanted="missing Windows qualification")
        self.put("dirty.txt", "dirty")
        self.route("verify", wanted="untracked")
        (self.root / "dirty.txt").unlink()
        self.env["ROUTE_VALUE_PROJECTION"] = "foreign"
        self.route("verify", wanted="unexpected override")
        self.env.pop("ROUTE_VALUE_PROJECTION")
        self.route("verify")
        self.git("push", "origin", "main")
        first = self.first.encode()
        zero = b"0" * len(first)
        self.assertEqual(self.captured_hook(), [b"refs/heads/main " + first + b" refs/heads/main " + zero])
        self.assertEqual((self.root / ".git" / "hook-args").read_text().splitlines(),
                         ["origin", self.remote.as_posix()])

        self.put("fixture.txt", "second update\n")
        second = self.commit("second qualified fixture")
        self.route("verify")
        self.git("update-ref", "refs/heads/extra", self.first)
        self.git("push", "origin", "main", "extra")
        self.assertCountEqual(self.captured_hook(), [
            b"refs/heads/main " + second.encode() + b" refs/heads/main " + first,
            b"refs/heads/extra " + first + b" refs/heads/extra " + zero,
        ])

        receipt = self.directory / "route-verification" / f"{second}.json"
        recorded = json.loads(receipt.read_bytes())
        attempt = receipt.parent / recorded["attempt"]
        log = attempt / "test.log"
        original_log = log.read_bytes()
        log.write_bytes(b"stale")
        self.git("push", "origin", "main:refs/heads/stale", wanted="qualification logs differ")
        log.write_bytes(original_log)
        recorded["source"] = self.first
        receipt.write_text(json.dumps(recorded))
        self.git("push", "origin", "main:refs/heads/wrong-source", wanted="different source, platform or suite")
        recorded["source"] = second
        recorded["os"] = "Linux"
        receipt.write_text(json.dumps(recorded))
        self.git("push", "origin", "main:refs/heads/wrong-platform", wanted="different source, platform or suite")
        self.put("tests/negative.rs", "#[test] fn failing() { panic!() }\n")
        self.run_command(["rustfmt", "--edition", "2024", "tests/negative.rs"])
        self.commit("test failure fixture")
        self.route("verify", wanted="1 failed")
        self.git("push", "origin", "main", wanted="missing Windows qualification")
        self.assertEqual(self.git("ls-remote", "origin", "refs/heads/main").split()[0], second)
        self.assertFalse(self.git("ls-remote", "origin", "refs/heads/wrong-platform"))

        self.put("tests/negative.rs", "#[deny(clippy::unwrap_used)]\n#[test]\nfn bad() {\n    std::env::var(\"MISSING\").unwrap();\n}\n")
        self.run_command(["rustfmt", "--edition", "2024", "tests/negative.rs"])
        self.commit("lint failure fixture")
        self.route("verify", wanted="unwrap")
        self.put("dirty.txt", "fixture\n")
        self.env.pop("ROUTE_VERIFY_SCRATCH")
        self.git("push", "origin", ":extra")
        self.assertEqual(self.captured_hook(), [b"(delete) " + zero + b" refs/heads/extra " + first])
        self.assertFalse(self.git("ls-remote", "origin", "refs/heads/extra"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
