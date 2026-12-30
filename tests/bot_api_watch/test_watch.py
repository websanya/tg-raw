import copy
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "tests/bot_api_watch/fixtures/bot-api-10.5"
spec = importlib.util.spec_from_file_location("watch", ROOT / "scripts/bot_api_watch.py")
watch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(watch)
SHA = "a" * 40


def sample(version="10.5"):
    return {"version": f"Bot API {version}", "methods": {
        "getMe": {"name": "getMe", "returns": ["User"]}},
        "types": {"User": {"name": "User", "fields": [
            {"name": "type", "types": ["String"], "required": True, "description": 'Can be "a" or "b"'},
            {"name": "id", "types": ["Integer"], "required": True}]}}}


def union_sample(variants, version="10.5"):
    data = sample(version)
    data["types"]["RichText"] = {"name": "RichText", "subtypes": list(variants)}
    data["types"]["RichTextBold"] = {
        "name": "RichTextBold", "subtype_of": ["RichText"],
        "fields": [{"name": "text", "types": ["RichText"], "required": True}]}
    return data


def normalize(data, baseline=None):
    return watch.normalize(data, SHA, "**" + data["version"] + "**",
                           "[getMe](/bots/api/methods/getme.md)",
                           "[User](/bots/api/types/user.md)",
                           baseline=baseline)


def make_candidate_snapshot(version="10.6"):
    snap = normalize(sample(version))
    snap["source_sha256"] = "b" * 64
    return snap, watch.semantic_digest(snap)


def write_inputs(directory, data):
    directory.mkdir()
    (directory / "sha.txt").write_text(SHA + "\n")
    (directory / "api.json").write_text(json.dumps(data))
    (directory / "changelog.md").write_text("**" + data["version"] + "**\n")
    (directory / "official.md").write_text("[getMe](/bots/api/methods/getme.md)\n")
    (directory / "types.md").write_text("[User](/bots/api/types/user.md)\n")


def fake_native(directory):
    (directory / "payloads").mkdir(parents=True)
    (directory / "types").mkdir()
    (directory / "payloads/get_me.rs").write_text("pub GetMe (GetMeSetters) => User {}\n")
    (directory / "types/user.rs").write_text("pub struct User;\n")
    return directory


def run_watch(*args):
    return subprocess.run(
        [sys.executable, str(ROOT / "scripts/bot_api_watch.py"), *map(str, args)],
        cwd=ROOT, capture_output=True, text=True, timeout=60)


class FakeResponse:
    def __init__(self, body, content_length=None):
        self._buf = io.BytesIO(body)
        self.headers = {} if content_length is None else {"Content-Length": str(content_length)}

    def read(self, n=-1):
        return self._buf.read(n)


class WatchTests(unittest.TestCase):
    def test_synthetic_new_version(self):
        old = normalize(sample())
        data = sample("10.6")
        data["methods"]["newMethod"] = {"name": "newMethod", "returns": ["User"]}
        data["types"]["User"]["fields"].append({"name": "extra", "types": ["String"], "required": False})
        data["types"]["User"]["fields"][0]["description"] = 'Can be "a", "b", or "c"'
        new = normalize(data)
        delta = watch.changes(old, new)
        self.assertEqual(len(delta), 3)
        self.assertEqual({(d["symbol"], d.get("field")) for d in delta},
                         {("newMethod", None), ("User", "extra"), ("User", "type")})
        self.assertEqual(delta[-1]["after"]["enum_hint"], ["a", "b", "c"])
        text, fixtures = watch.report(old, new, delta, {"types": {"user"}, "methods": set()},
                                      {"types": set(), "methods": {"newmethod"}})
        self.assertIn("teloxide-core", text)
        self.assertIn("tg-raw", text)
        self.assertEqual(len(fixtures), 3)

    def test_same_semantics_prose_and_order(self):
        a, b = sample(), sample()
        b["types"]["User"]["fields"].reverse()
        b["types"]["User"]["fields"][0]["description"] = "description changed"
        self.assertEqual(watch.changes(normalize(a), normalize(b)), [])

    def test_incomplete_or_wrong_version_rejected(self):
        data = sample()
        with self.assertRaises(ValueError):
            watch.normalize(data, SHA, "**Bot API 10.6**", "[x](/bots/api/methods/getme.md)", "[x](/bots/api/types/user.md)")
        # Top heading in a new format must not silently fall through to an older bold heading.
        with self.assertRaises(ValueError):
            watch.normalize(data, SHA, "## Bot API 10.6\n\n**Bot API 10.5**",
                            "[getMe](/bots/api/methods/getme.md)", "[User](/bots/api/types/user.md)")
        data["types"].clear()
        with self.assertRaises(ValueError):
            normalize(data)
        data = sample()
        data["types"]["User"]["fields"][0]["required"] = "false"
        with self.assertRaises(ValueError):
            normalize(data)
        data = sample()
        data["types"]["User"]["fields"][0]["types"] = ["NonexistentType"]
        with self.assertRaises(ValueError):
            normalize(data)
        with self.assertRaises(ValueError):
            watch.strict_loads('{"duplicate": 1, "duplicate": 2}')
        data = sample()
        data["types"]["User"]["fields"][0]["description"] = "new prose wording"
        with self.assertRaises(ValueError):
            watch.changes(normalize(sample()), normalize(data))

    def test_string_to_object_type_change_not_flagged_as_enum_wording(self):
        old = normalize(sample())
        data = sample("10.6")
        data["types"]["User"]["fields"][0] = {"name": "type", "types": ["User"], "required": True, "description": "now object"}
        new = normalize(data)
        delta, flags = watch.changes_with_flags(old, new)
        self.assertEqual(flags, [])
        self.assertEqual(len(delta), 1)
        self.assertEqual(delta[0]["after"]["types"], ["User"])

    def test_union_links_and_version_normalization(self):
        data = sample()
        data["types"]["User"]["subtypes"] = ["Array of Nonexistent"]
        with self.assertRaises(ValueError):
            normalize(data)
        data = sample()
        data["types"]["User"]["subtypes"] = ["User"]
        with self.assertRaises(ValueError):
            normalize(data)
        # 10.5.0 -> 10.5 is equivalent, not a regression.
        self.assertEqual(watch.changes(normalize(sample("10.5.0")), normalize(sample("10.5"))), [])

    def test_recursive_union_preserves_variants(self):
        variants = ["String", "Array of RichText", "Array of Array of RichText", "RichTextBold"]
        first = normalize(union_sample(variants))
        preserved = first["types"]["RichText"]["subtypes"]
        self.assertEqual(preserved, sorted(variants))
        second = normalize(union_sample(preserved))
        self.assertEqual(second["types"]["RichText"]["subtypes"], preserved)
        self.assertEqual(watch.changes(first, second), [])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bot-api.json"
            watch.dump_snapshot(path, first)
            self.assertEqual(json.loads(path.read_text()), first)

    def test_array_edge_is_not_an_inheritance_cycle(self):
        data = sample()
        data["types"]["A"] = {"name": "A", "subtypes": ["Array of B"]}
        data["types"]["B"] = {"name": "B", "subtypes": ["A"]}
        normalize(data)

    def test_invalid_union_variants_rejected(self):
        cases = [
            ("Array of Unknown", "invalid subtypes reference"),
            ("Number", "invalid subtypes reference"),
            ("Array of ", "invalid RichText subtypes"),
            ("Array  of String", "invalid RichText subtypes"),
            ("String or Integer", "invalid RichText subtypes"),
            ("RichText", "invalid subtypes reference"),
        ]
        for variant, message in cases:
            with self.subTest(variant=variant), self.assertRaisesRegex(ValueError, message):
                normalize(union_sample([variant]))

    def test_invalid_subtype_of_rejected(self):
        for parent in ("Array of RichText", "String", "Unknown", "RichTextBold"):
            data = union_sample(["String"])
            data["types"]["RichTextBold"]["subtype_of"] = [parent]
            with self.subTest(parent=parent), self.assertRaisesRegex(ValueError, "invalid subtype_of reference"):
                normalize(data)

    def test_inheritance_cycles_rejected(self):
        for key in ("subtypes", "subtype_of"):
            data = sample()
            data["types"]["A"] = {"name": "A", key: ["B"]}
            data["types"]["B"] = {"name": "B", key: ["A"]}
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "cycle"):
                normalize(data)

    def test_union_variant_delta(self):
        smaller = ["String", "RichTextBold"]
        larger = ["String", "Array of RichText", "RichTextBold"]
        old, new = normalize(union_sample(smaller)), normalize(union_sample(larger))
        for before, after in ((old, new), (new, old)):
            self.assertEqual(watch.changes(before, after), [{
                "kind": "types", "symbol": "RichText", "change": "subtypes",
                "before": before["types"]["RichText"]["subtypes"],
                "after": after["types"]["RichText"]["subtypes"]}])
        reordered = normalize(union_sample(reversed(larger), version="10.5.0"))
        self.assertEqual(watch.changes(new, reordered), [])

    def test_enum_hint_drift_on_same_source_is_flagged(self):
        old, _ = make_candidate_snapshot("10.5")
        new = copy.deepcopy(old)
        new["types"]["User"]["fields"]["type"]["enum_hint"] = ["a", "b", "c"]
        delta, flags = watch.changes_with_flags(old, new)
        self.assertEqual(len(delta), 1)
        self.assertEqual(flags, [watch.ENUM_DRIFT_FLAG])
        with self.assertRaises(ValueError):
            watch.changes(old, new)
        # A different or unknown source is an ordinary upstream change.
        for source_sha256 in ("c" * 64, None):
            other = dict(new, source_sha256=source_sha256)
            self.assertEqual(watch.changes_with_flags(old, other)[1], [])
        # Any other structural change alongside the hint is not hint-only drift.
        mixed = copy.deepcopy(new)
        mixed["types"]["User"]["fields"]["id"]["required"] = False
        self.assertNotIn(watch.ENUM_DRIFT_FLAG, watch.changes_with_flags(old, mixed)[1])
        added = copy.deepcopy(new)
        added["methods"]["other"] = {"fields": {}, "returns": ["User"]}
        self.assertNotIn(watch.ENUM_DRIFT_FLAG, watch.changes_with_flags(old, added)[1])

    def test_failure_before_candidate_writes_diagnostic(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            inputs, out = directory / "inputs", directory / "out"
            write_inputs(inputs, union_sample(["Array of Unknown"]))
            result = run_watch("--input-dir", inputs, "--out", out, "--bootstrap")
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertEqual({p.name for p in out.iterdir()}, {"failure.json", "report.md"})
            failure = json.loads((out / "failure.json").read_text())
            self.assertEqual(failure["stage"], "normalize")
            self.assertEqual(failure["version"], "10.5")
            self.assertEqual(failure["source_commit"], SHA)
            self.assertEqual(failure["source_sha256"],
                             hashlib.sha256((inputs / "api.json").read_bytes()).hexdigest())
            self.assertIn("invalid subtypes reference", failure["reason"])
            self.assertIn("invalid subtypes reference", (out / "report.md").read_text())

    def test_baseline_load_failure_and_existing_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            out = directory / "out"
            result = run_watch("--baseline", directory / "missing.json", "--out", out)
            self.assertEqual(result.returncode, 1, result.stderr)
            failure = json.loads((out / "failure.json").read_text())
            self.assertEqual(failure["stage"], "load-baseline")
            self.assertIsNone(failure["version"])
            before = {p.name: p.read_bytes() for p in out.iterdir()}
            again = run_watch("--baseline", directory / "missing.json", "--out", out)
            self.assertEqual(again.returncode, 1)
            self.assertIn("already exists", again.stderr)
            self.assertEqual({p.name: p.read_bytes() for p in out.iterdir()}, before)

    def test_flagged_candidate_keeps_manifest_and_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            inputs, first, second = directory / "inputs", directory / "first", directory / "second"
            native = fake_native(directory / "native")
            write_inputs(inputs, sample())
            result = run_watch("--input-dir", inputs, "--out", first, "--native-src", native, "--bootstrap")
            self.assertEqual(result.returncode, 0, result.stderr)
            baseline = json.loads((first / "bot-api.json").read_text())
            baseline["types"]["User"]["fields"]["type"]["enum_hint"] = ["a"]
            watch.dump_snapshot(directory / "baseline.json", baseline)
            result = run_watch("--input-dir", inputs, "--out", second, "--native-src", native,
                               "--baseline", directory / "baseline.json")
            self.assertEqual(result.returncode, 1, result.stderr)
            manifest = json.loads((second / "manifest.json").read_text())
            self.assertFalse(manifest["publish_allowed"])
            self.assertIn(watch.ENUM_DRIFT_FLAG, manifest["review_flags"])
            self.assertIn(watch.ENUM_DRIFT_FLAG, (second / "report.md").read_text())
            self.assertFalse((second / "failure.json").exists())

    def test_offline_fixture_end_to_end(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            out = directory / "out"
            result = run_watch("--input-dir", FIXTURE, "--out", out, "--bootstrap",
                               "--native-src", fake_native(directory / "native"))
            self.assertTrue((out / "manifest.json").is_file(), result.stderr)
            manifest = json.loads((out / "manifest.json").read_text())
            self.assertEqual(result.returncode, 0 if manifest["publish_allowed"] else 1, result.stderr)
            self.assertFalse(manifest["inventory_unavailable"])
            self.assertEqual(watch.version_key(manifest["version"]), (10, 5))
            self.assertTrue((out / "report.md").is_file())
            self.assertFalse((out / "failure.json").exists())
            source = json.loads((FIXTURE / "api.json").read_text())
            candidate = json.loads((out / "bot-api.json").read_text())
            for name, row in source["types"].items():
                if "subtypes" in row:
                    self.assertEqual(candidate["types"][name]["subtypes"], sorted(row["subtypes"]))

    def test_truncated_http_response_rejected(self):
        with self.assertRaises(ValueError):
            watch._read_bounded(FakeResponse(b"short", content_length=100), time.monotonic() + 5)
        self.assertEqual(watch._read_bounded(FakeResponse(b"exact", content_length=5), time.monotonic() + 5), b"exact")

    def test_reviewed_snapshot(self):
        data = json.loads((ROOT / "schema/bot-api.json").read_text())
        self.assertIsInstance(data["methods"], dict)
        self.assertIsInstance(data["types"], dict)
        self.assertTrue(data["methods"] and data["types"])
        self.assertIn("getMe", data["methods"])
        self.assertIn("MessageEntity", data["types"])
        self.assertEqual(watch.changes(data, data), [])

    def test_dedup_and_manifest_validation(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            snap, digest = make_candidate_snapshot("10.6")
            watch.dump_snapshot(directory / "bot-api.json", snap)
            (directory / "manifest.json").write_text(json.dumps({
                "changed": True, "publish_allowed": True, "review_flags": [],
                "version": "10.6", "semantic_sha256": digest,
            }))
            for name, source in {"gh": '#!/bin/sh\necho "${EXISTING:-0}"\n',
                                 "git": '#!/bin/sh\nprintf "%s" "${ORPHAN:-}"\n'}.items():
                path = directory / name
                path.write_text(source)
                path.chmod(0o755)
            env = dict(os.environ, PATH=f"{directory}:{os.environ['PATH']}")
            cmd = ["bash", str(ROOT / "scripts/publish-bot-api-draft.sh"), tmp, "example/repo"]
            for existing, orphan, code, message in [("0", "", 0, "Would create"), ("1", "", 0, "already exists"), ("0", "orphan", 1, "Branch exists")]:
                result = subprocess.run(cmd, env=dict(env, EXISTING=existing, ORPHAN=orphan), capture_output=True, text=True)
                self.assertEqual(result.returncode, code)
                self.assertIn(message, result.stdout + result.stderr)
            # String "false" for changed must be rejected (not treated as truthy).
            (directory / "manifest.json").write_text(json.dumps({
                "changed": "false", "publish_allowed": True, "review_flags": [],
                "version": "10.6", "semantic_sha256": digest,
            }))
            bad = subprocess.run(cmd, env=env, capture_output=True, text=True)
            self.assertNotEqual(bad.returncode, 0)
            (directory / "manifest.json").write_text(json.dumps({
                "changed": False, "publish_allowed": True, "review_flags": [],
                "version": "10.6", "semantic_sha256": digest,
            }))
            self.assertIn("No semantic change", subprocess.check_output(cmd, env=env, text=True))

    def test_synthetic_publish_and_orphan_recovery(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            bare, work, candidate, bin_dir = [directory / x for x in ("remote.git", "work", "candidate", "bin")]
            candidate.mkdir()
            bin_dir.mkdir()
            state = directory / "draft"
            fake = bin_dir / "gh"
            fake.write_text(
                '#!/bin/sh\n'
                'if [ "$2" = list ]; then [ -f "$DRAFT_STATE" ] && echo 1 || echo 0; exit 0; fi\n'
                'if [ "$2" = create ]; then\n'
                '  if [ "${FAIL_CREATE:-0}" = 1 ]; then echo "simulated gh failure" >&2; exit 1; fi\n'
                '  printf "%s" "$*" > "$DRAFT_STATE"; exit 0\n'
                'fi\n'
                'exit 1\n'
            )
            fake.chmod(0o755)
            env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", DRAFT_STATE=str(state),
                       GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
                       GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")
            env.pop("GITHUB_ACTIONS", None)

            def run(args, cwd=directory, extra_env=None):
                e = env if extra_env is None else dict(env, **extra_env)
                return subprocess.check_output(args, cwd=cwd, env=e, text=True, stderr=subprocess.STDOUT)

            run(["git", "init", "--bare", "--initial-branch=main", str(bare)])
            run(["git", "init", "--initial-branch=main", str(work)])
            (work / "schema").mkdir()
            (work / "schema/bot-api.json").write_text("{}")
            run(["git", "add", "schema"], work)
            run(["git", "commit", "-m", "fixture"], work)
            run(["git", "remote", "add", "origin", str(bare)], work)
            run(["git", "push", "-u", "origin", "main"], work)

            snap, digest = make_candidate_snapshot("10.6")
            branch = f"automation/bot-api-10.6-{digest[:16]}"
            watch.dump_snapshot(candidate / "bot-api.json", snap)
            (candidate / "fixtures.json").write_text("[]\n")
            (candidate / "report.md").write_text("# report\n")
            (candidate / "manifest.json").write_text(json.dumps({
                "changed": True, "publish_allowed": True, "review_flags": [],
                "version": "10.6", "semantic_sha256": digest,
            }))
            cmd = ["bash", str(ROOT / "scripts/publish-bot-api-draft.sh"), str(candidate), "example/repo", "--publish"]

            # Simulate push succeeding then gh pr create failing -> orphan branch.
            failed = subprocess.run(cmd, cwd=work, env=dict(env, FAIL_CREATE="1"), capture_output=True, text=True)
            self.assertNotEqual(failed.returncode, 0)
            run(["git", "switch", "main"], work)
            # Re-run recovers the verified orphan branch and opens the draft PR without force push.
            run(cmd, work)
            self.assertIn("--draft", state.read_text())
            self.assertEqual(run(["git", "show", "main:schema/bot-api.json"], bare), "{}")
            self.assertIn("already exists", run(cmd, work))
            self.assertEqual(run(["git", "branch", "--list"], bare).count(branch), 1)


if __name__ == "__main__":
    unittest.main()
