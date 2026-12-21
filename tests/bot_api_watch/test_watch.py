import copy
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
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


def normalize(data):
    return watch.normalize(data, SHA, "**" + data["version"] + "**",
                           "[getMe](/bots/api/methods/getme.md)",
                           "[User](/bots/api/types/user.md)")


class WatchTests(unittest.TestCase):
    def test_synthetic_new_version(self):
        old = normalize(sample())
        data = sample("10.6")
        data["methods"]["newMethod"] = {"name":"newMethod", "returns":["User"]}
        data["types"]["User"]["fields"].append({"name":"extra", "types":["String"], "required":False})
        data["types"]["User"]["fields"][0]["description"] = 'Can be "a", "b", or "c"'
        new = normalize(data)
        delta = watch.changes(old, new)
        self.assertEqual(len(delta), 3)
        self.assertEqual({(d["symbol"], d.get("field")) for d in delta},
                         {("newMethod",None), ("User","extra"), ("User","type")})
        self.assertEqual(delta[-1]["after"]["enum_hint"], ["a","b","c"])
        text, fixtures = watch.report(old, new, delta, {"types": {"user"}, "methods":set()},
                                      {"types":set(),"methods":{"newmethod"}})
        self.assertIn("teloxide-core", text)
        self.assertIn("tg-raw", text)
        self.assertEqual(len(fixtures), 3)

    def test_same_semantics_prose_and_order(self):
        a,b = sample(),sample()
        b["types"]["User"]["fields"].reverse()
        b["types"]["User"]["fields"][0]["description"] = "description changed"
        self.assertEqual(watch.changes(normalize(a), normalize(b)), [])

    def test_incomplete_or_wrong_version_rejected(self):
        data = sample()
        with self.assertRaises(ValueError):
            watch.normalize(data, SHA, "**Bot API 10.6**", "[x](/bots/api/methods/getme.md)", "[x](/bots/api/types/user.md)")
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

    def test_reviewed_snapshot(self):
        data = json.loads((ROOT / "schema/bot-api.json").read_text())
        self.assertGreaterEqual(len(data["methods"]), 194)
        self.assertGreaterEqual(len(data["types"]), 426)
        self.assertEqual(data["methods"]["getMe"]["returns"], ["BotFullInfo"])
        self.assertIn("date_time", data["types"]["MessageEntity"]["fields"]["type"]["enum_hint"])
        self.assertIn("setMySettings", data["methods"])
        self.assertEqual(watch.changes(data, data), [])

    def test_dedup_plan(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            (directory/"manifest.json").write_text(json.dumps({"changed":True,"version":"10.6","semantic_sha256":"a"*64}))
            for name, source in {"gh": '#!/bin/sh\necho "${EXISTING:-0}"\n',
                                 "git": '#!/bin/sh\nprintf "%s" "${ORPHAN:-}"\n'}.items():
                path = directory/name
                path.write_text(source)
                path.chmod(0o755)
            env = dict(os.environ, PATH=f"{directory}:{os.environ['PATH']}")
            cmd = ["bash",str(ROOT/"scripts/publish-bot-api-draft.sh"),tmp,"example/repo"]
            for existing, orphan, code, message in [("0","",0,"Would create"), ("1","",0,"already exists"), ("0","orphan",1,"Branch exists")]:
                result = subprocess.run(cmd, env=dict(env,EXISTING=existing,ORPHAN=orphan), capture_output=True,text=True)
                self.assertEqual(result.returncode,code)
                self.assertIn(message,result.stdout+result.stderr)
            (directory/"manifest.json").write_text(json.dumps({"changed":False,"version":"10.6","semantic_sha256":"a"*64}))
            self.assertIn("No semantic change",subprocess.check_output(cmd,env=env,text=True))

    def test_synthetic_publish_creates_one_branch_and_draft(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            bare, work, candidate, bin_dir = [directory/x for x in ("remote.git","work","candidate","bin")]
            candidate.mkdir()
            bin_dir.mkdir()
            state = directory/"draft"
            fake = bin_dir/"gh"
            fake.write_text(
                '#!/bin/sh\n'
                'if [ "$2" = list ]; then [ -f "$DRAFT_STATE" ] && echo 1 || echo 0; exit 0; fi\n'
                'if [ "$2" = create ]; then printf "%s" "$*" > "$DRAFT_STATE"; exit 0; fi\n'
                'exit 1\n'
            )
            fake.chmod(0o755)
            env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", DRAFT_STATE=str(state),
                       GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
                       GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")
            env.pop("GITHUB_ACTIONS", None)
            def run(args,cwd=directory):
                return subprocess.check_output(args,cwd=cwd,env=env,text=True,stderr=subprocess.STDOUT)
            run(["git","init","--bare","--initial-branch=main",str(bare)])
            run(["git","init","--initial-branch=main",str(work)])
            (work/"schema").mkdir()
            (work/"schema/bot-api.json").write_text("{}")
            run(["git","add","schema"],work)
            run(["git","commit","-m","fixture"],work)
            run(["git","remote","add","origin",str(bare)],work)
            run(["git","push","-u","origin","main"],work)
            for name in ("bot-api.json","fixtures.json","report.md"):
                (candidate/name).write_text("candidate")
            (candidate/"manifest.json").write_text(json.dumps({"changed":True,"version":"10.6","semantic_sha256":"a"*64}))
            cmd=["bash",str(ROOT/"scripts/publish-bot-api-draft.sh"),str(candidate),"example/repo","--publish"]
            run(cmd,work)
            self.assertIn("--draft",state.read_text())
            self.assertEqual(run(["git","show","automation/bot-api-10.6-aaaaaaaaaaaaaaaa:schema/bot-api.json"],bare),"candidate")
            self.assertEqual(run(["git","show","main:schema/bot-api.json"],bare),"{}")
            run(["git","switch","main"],work)
            self.assertIn("already exists",run(cmd,work))
            self.assertEqual(run(["git","branch","--list"],bare).count("automation/bot-api-10.6-aaaaaaaaaaaaaaaa"),1)


if __name__ == "__main__":
    unittest.main()
