"""Qualify Route on Windows and compose the repository's pre-push checks."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASELINE = "semantic-baseline.json"
# The reviewed baseline in Git. A deliberate refresh updates this pin with the baseline.
BASELINE_BLOB = "5febf13bd2f691218aad9b947cdd3a28ce268ce6"
RECEIPT_FORMAT = "route-verification/1"
OID = re.compile(rb"(?:[0-9a-f]{40}|[0-9a-f]{64})")
TEST_RESULT = re.compile(r"test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored")
STEPMAP = {
    "policy": ["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-File", "tools/verify-policy.ps1"],
    "format": ["cargo", "fmt", "--all", "--", "--check"],
    "clippy": ["cargo", "clippy", "--locked", "--all-targets", "--", "-D", "warnings"],
    "build": ["cargo", "build", "--locked", "--bins", "--examples"],
    "test": ["cargo", "test", "--locked"],
    "docs": ["cargo", "doc", "--locked", "--no-deps"],
}
REQUIRED = frozenset("""
ambiguous_width_keeps_the_original_endpoint_spelling
arbitrarily_large_endpoints_have_bounded_expansion_and_exact_counts
ascending_neighbors_and_separator_spellings
boolean_flags_reject_inline_values
configured_empty_index_is_a_routing_result
container_repo_keys_keep_number_spelling_and_scalar_overrides
declared_extension_limits_are_not_promoted_and_handoff_errors_survive
descending_direction_and_zero_boundary
dispatch_checks_only_projected_number_tokens_at_any_depth
dispatch_preserves_definition_selectors_from_the_selected_manifest
dispatch_refuses_definitions_that_escape_the_manifest_root_through_a_link
dispatch_refuses_definitions_that_name_the_manifest_root
dispatch_refuses_mid_path_drive_segments
dispatch_refuses_observers_without_a_definition_file_path
dispatch_refuses_win32_root_and_device_aliases
dispatch_rejects_distinct_families_with_the_same_qualified_key
dispatch_requires_complete_manifests_and_an_active_observer
drive_components_fail_before_family_filtering
embedded_crlf_is_not_doubled_on_windows
emitted_surrogates_fail_strict_utf8_after_projection
endpoint_repository_identity_and_diagnostic_priority
exactly_one_thousand_expands_and_one_more_retains_endpoints
expansion_budget_resets_for_each_row
hoisted_regexes_stop_at_next_markdown_heading
index_selection_is_lazy_and_relative_to_the_executable
load_and_read_prose_refuse_files_exceeding_16_mib
malformed_index_root_or_manifests_returns_error
missing_heading_and_unreadable_definition_remain_none
nominated_constants_preserve_earlier_refusals_and_other_nominations
nonalphabetic_extension_key_order_is_preserved
nonfinite_constants_in_unused_fields_do_not_discard_manifest
nonnumeric_private_key_remains_an_object
nonobject_family_returns_library_and_cli_error
nonobject_handoff_returns_a_library_error
nonobject_handoff_uses_the_cli_error_path
null_and_empty_object_handoffs_keep_their_existing_normalization
numeric_private_key_remains_an_object
numeric_repo_family_keys_match_python_decoded_str_identity
numeric_width_and_equal_endpoint_survive
observer_sources_use_python_code_point_order
only_indexed_siblings_are_readable_for_discovery_and_never_dispatch
per_row_budget_is_spent_before_deduplication
prose_range_limits_are_retained_in_rows_and_aggregated_once
range_order_deduplication_and_bearing_selection_are_preserved
reference_assembler_switches_discovery_fallback_but_not_dispatch
refused_ranges_do_not_spend_the_expansion_budget
resolve_accepts_in_root_relative_paths_and_strips_line_and_fragment
resolve_rejects_parent_traversal_and_absolute_paths
signed_extension_below_i64_is_exact
sixty_four_scalar_path_does_not_panic
slash_prefix_is_not_a_string_prefix
unicode_decimal_endpoints_expand_without_silent_refusal
unicode_identifier_categories_use_the_shared_python_regex_contract
unsigned_extension_beyond_u64_is_exact
unused_high_and_low_surrogates_preserve_assembler
valid_object_handoffs_preserve_extensions_and_field_order
value::surrogate_tests::string_units_keys_pairing_and_replacement_scalar_are_distinct
value::tests::container_fallback_indexes_keys_like_object_insert
value::tests::container_fallback_keeps_scalar_and_syntax_validation
value::tests::duplicate_keys_and_deep_containers_keep_previous_admission
value::tests::scalar_tokens_keep_strict_json_admission
wrong_prefix_and_no_observer_neighbors_keep_their_meaning
""".split())
OUTPUTS = ("route.exe", "examples/string_projection.exe", "examples/value_projection.exe")
# External qualification tools by role. Each variable names an executable path
# or a command on PATH.
EXTERNAL = {"profiler": "ROUTE_VERIFY_PROFILER", "screen": "ROUTE_VERIFY_SCREEN"}


def run(args, *, input_bytes=None, capture=False, env=None, check=True):
    return subprocess.run(
        args, cwd=ROOT, input=input_bytes, stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.STDOUT if capture else None, check=check, env=env,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )


def git(*args, input_bytes=None):
    return run(["git", "--no-replace-objects", *args], input_bytes=input_bytes, capture=True).stdout


def revision(spec):
    return git("rev-parse", "--verify", spec).decode("ascii").strip()


def tree_entry(commit, path):
    entry = git("ls-tree", commit, "--", path).split()
    if len(entry) < 3 or entry[0] not in {b"100644", b"100755"} or entry[1] != b"blob":
        raise ValueError(f"{path} must be a regular file in {commit}")
    return entry[2].decode("ascii")


def digest(path):
    with Path(path).open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def scratch():
    location = os.environ.get("ROUTE_VERIFY_SCRATCH")
    if not location or not Path(location).is_dir() or Path(location).resolve().is_relative_to(ROOT):
        raise ValueError("set ROUTE_VERIFY_SCRATCH to an existing private verification directory")
    directory = Path(location).resolve() / "route-verification"
    directory.mkdir(exist_ok=True)
    return directory


def verify_checkout(commit):
    head = revision("HEAD^{commit}")
    if git("rev-parse", "--is-shallow-repository").strip() != b"false":
        raise ValueError("verification requires full Git history")
    if any(entry[:1] == b"S" or entry[:1].islower()
           for entry in git("ls-files", "-v", "-z").split(b"\0")):
        raise ValueError("remove skip-worktree and assume-unchanged flags before qualification")
    if git("ls-files", "--others", "--exclude-standard", "-z"):
        raise ValueError("checkout has untracked source files")
    git("diff-files", "--quiet", "--")
    if commit != head or git("status", "--porcelain=v1", "-z"):
        raise ValueError("verification requires a clean checkout of the candidate")


def source(commit):
    fields = {
        "source": commit,
        "tree": revision(f"{commit}^{{tree}}"),
        "lock_sha256": hashlib.sha256(git("cat-file", "blob", tree_entry(commit, "Cargo.lock"))).hexdigest(),
        "baseline_blob": tree_entry(commit, BASELINE),
    }
    if fields["baseline_blob"] != BASELINE_BLOB:
        raise ValueError("baseline changed from the reviewed Git blob")
    tree_entry(commit, "semantic-profile.json")
    fields["parent"] = git("rev-list", "--parents", "-n", "1", commit).decode().split()[1:]
    fields["delta"] = hashlib.sha256(git("diff-tree", "--root", "-r", "--no-abbrev", commit)).hexdigest()
    fields["profile_blob"] = tree_entry(commit, "semantic-profile.json")
    return fields


def fingerprint():
    if sys.version_info < (3, 15, 2):
        raise ValueError("Python 3.15.2 or newer is required")
    if sys.platform != "win32":
        raise ValueError("Route qualification requires native Windows")
    return {"os": platform.system(), "architecture": platform.machine()}


def external(name):
    location = os.environ.get(EXTERNAL[name])
    path = Path((location and shutil.which(location)) or "")
    if not path.is_file():
        raise ValueError(f"set {EXTERNAL[name]} to the {name} executable")
    return path


def toolchain():
    binaries = {"python": Path(sys.executable)}
    # Git for Windows exposes a launcher in cmd/ and prepends the actual
    # Git executable's directory when it starts hooks.
    git_binary = Path(git("--exec-path").decode().strip()) / "git.exe"
    if not git_binary.is_file():
        git_binary = Path(shutil.which("git"))
    binaries["git"] = git_binary
    pwsh = shutil.which("pwsh")
    if pwsh is None:
        raise ValueError("PowerShell 7 is required")
    binaries["pwsh"] = Path(pwsh)
    for name in ("cargo", "rustc", "cargo-clippy", "clippy-driver"):
        path = run(["rustup", "which", name], capture=True).stdout.decode().strip()
        binaries[name] = Path(path)
    for name in ("rustfmt", "rustdoc", "cargo-fmt"):
        binaries[name] = Path(run(["rustup", "which", name], capture=True).stdout.decode().strip())
    for name in ("rustup", "python3.15.exe"):
        binaries[name] = Path(shutil.which(name) or "")
        if not binaries[name].is_file():
            raise ValueError(f"missing tool {name}")
    for name in EXTERNAL:
        binaries[name] = external(name)
    return binaries


def write_atomic(path, data, directory):
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as handle:
        temporary = Path(handle.name)
        handle.write(data)
    try:
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def versions(tools):
    return {name: run([str(path), "--version"], capture=True).stdout.decode().strip()
            for name, path in tools.items()}


def identities(raw):
    text = raw.decode("utf-8", errors="strict")
    totals = TEST_RESULT.findall(text)
    names = sorted(re.findall(r"^test (.+?) \.\.\. ok\r?$", text, re.MULTILINE))
    if (not totals or not REQUIRED.issubset(names) or len(names) != len(set(names))
            or sum(int(t[0]) for t in totals) != len(names)
            or any(int(t[1]) or int(t[2]) for t in totals)
            or re.search(r"[1-9]\d* filtered out", text)):
        raise ValueError("missing, duplicate, ignored or filtered test")
    return names


def measurement(raw, commit, producer):
    report = json.loads(raw)
    if (report["commit"] != commit or report["producer"]["binary_sha256"] != producer
            or report["passed"] is not True or report["budget_violations"] != []):
        raise ValueError("wrong measurement source, producer or budget violation")
    return report["summary"]


def commands():
    return {**STEPMAP, "profile": [
        "profiler", "check", ".", "--require-profile", "--base", BASELINE,
        "--window", "100", "--json",
    ]}


def artifacts(attempt):
    return {name: digest(attempt / "build" / "debug" / name) for name in OUTPUTS}


def verify(candidate):
    platform_info = fingerprint()
    commit = revision(f"{candidate or 'HEAD'}^{{commit}}")
    if candidate is not None and candidate != commit:
        raise ValueError("--candidate requires a full commit OID")
    directory = scratch()
    receipt = directory / f"{commit}.json"
    receipt.unlink(missing_ok=True)
    git("update-index", "--refresh")
    verify_checkout(commit)
    source_info = source(commit)
    binaries = toolchain()
    hashes = {name: digest(path) for name, path in binaries.items()}
    env = os.environ.copy()
    for name in ("ROUTE_TEST_BINARY", "ROUTE_VALUE_PROJECTION", "ROUTE_TEST_SCRATCH",
                 "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        if name in env:
            raise ValueError(f"unexpected override {name}")
    env.pop("ROUTE_INDEX", None)
    attempt = Path(tempfile.mkdtemp(prefix=f"{commit[:12]}-", dir=directory))
    fixtures = attempt / "fixtures"
    fixtures.mkdir()
    env.update(CARGO_BUILD_JOBS="8", RUST_TEST_THREADS="1", CARGO_TARGET_DIR=str(attempt / "build"),
               RUSTC=str(binaries["rustc"]), RUSTDOC=str(binaries["rustdoc"]),
               ROUTE_TEST_SCRATCH=str(fixtures), TEMP=str(attempt), TMP=str(attempt))
    env["PATH"] = str(binaries["cargo"].parent) + os.pathsep + env["PATH"]
    logs = {}
    exits = {}
    steps = commands()
    for step, (tool, *args) in steps.items():
        print(f"Route verify {step}", flush=True)
        result = run([str(binaries[tool]), *args], capture=True, check=False, env=env)
        output = result.stdout
        (attempt / f"{step}.log").write_bytes(output)
        exits[step] = result.returncode
        logs[step] = hashlib.sha256(output).hexdigest()
        result.check_returncode()
        if step == "build":
            tested = artifacts(attempt)
        if step == "test":
            names = identities(output)
        if step == "profile":
            summary = measurement(output, commit, hashes["profiler"])
    if artifacts(attempt) != tested or not any(fixtures.iterdir()):
        raise ValueError("tested artifacts or fixture source mismatch")
    verify_checkout(commit)
    record = {
        "format": RECEIPT_FORMAT, **platform_info, **source_info,
        "commands": steps, "exits": exits, "tests": names, "logs_sha256": logs,
        "attempt": attempt.name, "artifacts": tested, "profile": summary,
        "tools_sha256": hashes, "tools_version": versions(binaries),
    }
    if hashes != {name: digest(path) for name, path in toolchain().items()}:
        raise ValueError("tools changed during qualification")
    write_atomic(receipt, json.dumps(record, indent=2).encode() + b"\n", directory)
    print(f"Route verified {commit} with {len(names)} tests")


def require_receipt(commit):
    steps = commands()
    required = {"format": RECEIPT_FORMAT, **fingerprint(), **source(commit), "commands": steps}
    directory = scratch()
    try:
        record = json.loads((directory / f"{commit}.json").read_bytes())
    except FileNotFoundError:
        raise ValueError(f"missing Windows qualification for {commit}") from None
    if not isinstance(record, dict) or any(record.get(k) != v for k, v in required.items()):
        raise ValueError(f"qualification identifies a different source, platform or suite: {commit}")
    if record.get("exits") != dict.fromkeys(steps, 0):
        raise ValueError("missing or failed verification step")
    attempt = (directory / record["attempt"]).resolve()
    if attempt.parent != directory or not attempt.name.startswith(commit[:12] + "-"):
        raise ValueError("wrong verification attempt")
    tools = toolchain()
    hashes = {name: digest(path) for name, path in tools.items()}
    if record["tools_sha256"] != hashes or record["tools_version"] != versions(tools):
        raise ValueError("toolchain changed")
    if record["artifacts"] != artifacts(attempt):
        raise ValueError("tested executable changed")
    for step in steps:
        raw = (attempt / f"{step}.log").read_bytes()
        if record["logs_sha256"][step] != hashlib.sha256(raw).hexdigest():
            raise ValueError("qualification logs differ")
        if step == "test" and identities(raw) != record["tests"]:
            raise ValueError("wrong test identities")
        if step == "profile" and measurement(raw, commit, hashes["profiler"]) != record["profile"]:
            raise ValueError("wrong measurement")


def hook_paths():
    hook = Path(git("rev-parse", "--path-format=absolute", "--git-path", "hooks/pre-push").decode().strip())
    return hook, hook.with_name("pre-push.route-original")


def install_hook():
    hook, original = hook_paths()
    if hook.is_symlink() or original.is_symlink():
        raise ValueError("refusing symlinked pre-push hook")
    installed = hook.read_bytes()
    if installed.startswith(b"#!/bin/sh\n# Route pre-push adapter\n"):
        if not original.is_file():
            raise ValueError("composed pre-push is missing its original hook")
        return
    header = installed.splitlines()[0] if installed else b""
    if header not in {b"#!/bin/sh", b"#!/usr/bin/env sh"}:
        raise ValueError("expected an installed shell pre-push hook")
    if original.exists() and original.read_bytes() != installed:
        raise ValueError("another pre-push hook already occupies the original-hook path")
    if not original.exists():
        with original.open("xb") as handle:
            handle.write(installed)
    python = shlex.quote(Path(shutil.which("python3.15.exe")).as_posix())
    adapter = f'#!/bin/sh\n# Route pre-push adapter\nexec {python} -B tools/verify.py pre-push "$@"\n'
    write_atomic(hook, adapter.encode("utf-8"), hook.parent)
    print("Installed Route pre-push with its original hook preserved")


def outgoing_tuples(raw):
    for line in raw.splitlines():
        columns = line.split()
        if len(columns) != 4 or not OID.fullmatch(columns[1]) or not OID.fullmatch(columns[3]):
            raise ValueError("invalid Git pre-push tuple")
        local_ref, local_oid, remote_ref, remote_oid = columns
        if len(local_oid) != len(remote_oid):
            raise ValueError("mixed Git object formats in pre-push tuple")
        yield local_ref, local_oid.decode("ascii"), remote_ref, remote_oid.decode("ascii")


def pre_push(remote, url):
    raw = sys.stdin.buffer.read()
    _, original = hook_paths()
    if not original.is_file():
        raise ValueError("original pre-push hook is missing")
    # Git's stdin is consumed once. The incumbent hook receives the same bytes
    # and remote arguments, including first pushes, multiple refs and deletions.
    run(["sh", str(original), remote, url], input_bytes=raw)
    if not raw:
        raise ValueError("empty Git pre-push input")
    commits = set()
    for _, new_oid, _, old_oid in outgoing_tuples(raw):
        if set(new_oid) == {"0"}:
            continue
        commit = revision(f"{new_oid}^{{commit}}")
        if set(old_oid) != {"0"}:
            revision(f"{old_oid}^{{object}}")
        screen = [str(external("screen")), "check", "--repo", str(ROOT), "--remote", remote, "--ref", commit]
        if set(old_oid) == {"0"}:
            screen.append("--all")
        run(screen)
        commits.add(commit)
    if commits:
        git("update-index", "--refresh")
        verify_checkout(revision("HEAD^{commit}"))
    for commit in sorted(commits):
        require_receipt(commit)
        print(f"Route pre-push verified {commit}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("verify")
    check.add_argument("--candidate", help="full commit OID of the clean checkout")
    commands.add_parser("install-hook")
    hook = commands.add_parser("pre-push")
    hook.add_argument("remote")
    hook.add_argument("url")
    args = parser.parse_args()
    try:
        if args.command == "verify":
            verify(args.candidate)
        elif args.command == "install-hook":
            install_hook()
        else:
            pre_push(args.remote, args.url)
    except subprocess.CalledProcessError as exc:
        if exc.stdout:
            sys.stderr.buffer.write(exc.stdout)
        print(f"Route verification failed (exit {exc.returncode}): {exc.cmd[0]}", file=sys.stderr)
        return exc.returncode
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"Route verification failed: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
