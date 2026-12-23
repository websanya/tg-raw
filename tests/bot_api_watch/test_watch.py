import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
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


def normalize(data, baseline=None):
    return watch.normalize(data, SHA, "**" + data["version"] + "**",
                           "[getMe](/bots/api/methods/getme.md)",
                           "[User](/bots/api/types/user.md)",
                           baseline=baseline)


def make_candidate_snapshot(version="10.6"):
    snap = normalize(sample(version))
    snap["source_sha256"] = "b" * 64
    return snap, watch.semantic_digest(snap)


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
        data["types"]["User"]["subtypes"] = ["Array of Integer"]
        with self.assertRaises(ValueError):
            normalize(data)
        data = sample()
        data["types"]["User"]["subtypes"] = ["User"]
        with self.assertRaises(ValueError):
            normalize(data)
        # 10.5.0 -> 10.5 is equivalent, not a regression.
        self.assertEqual(watch.changes(normalize(sample("10.5.0")), normalize(sample("10.5"))), [])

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
