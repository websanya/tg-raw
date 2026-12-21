#!/usr/bin/env python3
"""Verify example configuration, image version and disposable volume persistence."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import uuid
import time

HERE = Path(__file__).resolve().parent
REVIEW = json.loads((HERE / "image-compatibility.json").read_text())
FAKE = dict(os.environ, TELEGRAM_API_ID="12345", TELEGRAM_API_HASH="0" * 32,
            BOT_TOKEN="fixture-only-not-a-real-token", TEST_CHAT_ID="123", BOT_MODE="webhook")


def config(local=False):
    args = ["docker", "compose", "--env-file", "/dev/null", "-f", str(HERE / "compose.yml")]
    if local:
        args += ["-f", str(HERE / "compose.local.yml")]
    args += ["config", "--format", "json"]
    return json.loads(subprocess.check_output(args, env=FAKE, text=True))


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def verify_config(config, local):
    services = config["services"]
    api, bot = services["telegram-bot-api"], services["bot"]
    version = REVIEW["bot_api_version"]
    require(re.fullmatch(r"aiogram/telegram-bot-api:" + re.escape(version) + r"@sha256:[a-f0-9]{64}", api["image"]),
            "server version or digest not pinned")
    require(api["image"] == REVIEW["server_image"], "image changed: review compatibility record")
    for service in (api, bot):
        require(not service.get("ports"), "no published ports allowed")
        for key in ("privileged", "cap_add", "devices", "network_mode", "pid", "ipc"):
            require(not service.get(key), f"unexpected privileged/host setting: {key}")
        require(service.get("read_only") and service.get("user") == "101:101", "non-root read-only service required")
        require("ALL" in service.get("cap_drop", []), "capabilities must be dropped")
        require("no-new-privileges:true" in service.get("security_opt", []), "no-new-privileges required")
    require(config["networks"]["private"]["internal"], "private network must be internal")
    require(set(api["networks"]) == {"private","egress"} and set(bot["networks"]) == {"private"},
            "only API server may have egress")
    source = {v["source"]:v for v in api["volumes"]}
    require(len(api["volumes"]) == 2 and set(source) == {"api-state","api-files"}
            and all(v["type"]=="volume" for v in api["volumes"]), "only named server volumes allowed")
    require(source["api-state"]["target"] == "/var/lib/telegram-bot-api", "state mount missing")
    require(source["api-files"]["target"] == "/tmp/telegram-bot-api", "files mount missing")
    require(("--local" in api["command"]) == local, "unexpected --local flag")
    require(bot["environment"]["BOT_MODE"] == ("webhook" if local else "polling"), "unexpected bot mode")
    require(bot["environment"]["BOT_API_URL"] == "http://telegram-bot-api:8081", "unexpected endpoint")
    mounts = bot.get("volumes", [])
    if local:
        require(len(mounts) == 1 and mounts[0]["source"] == "api-files" and
                mounts[0]["target"] == "/mnt/bot-api" and mounts[0]["read_only"] and mounts[0]["type"] == "volume",
                "local bot requires only read-only files volume")
        require(bot["environment"]["LOCAL_SERVER_ROOT"] == "/tmp/telegram-bot-api" and
                bot["environment"]["LOCAL_MOUNT_ROOT"] == "/mnt/bot-api", "mapping mismatch")
    else:
        require(not mounts, "normal mode must not share server file volume")


def runtime():
    image = REVIEW["server_image"]
    # Pull separately: a cold CI runner writes pull progress to stderr,
    # whereas the server binary also prints --version to stderr.
    subprocess.run(["docker","pull",image],check=True)
    common = ["docker", "run", "--pull=never", "--rm", "--network", "none", "--read-only", "--cap-drop", "ALL",
              "--security-opt", "no-new-privileges", "--user", "101:101"]
    version = subprocess.check_output(common + ["--entrypoint", "telegram-bot-api", image, "--version"], text=True, stderr=subprocess.STDOUT).strip()
    require(version == "Bot API " + REVIEW["bot_api_version"], "binary version mismatch")
    names = ["tg-raw-fixture-" + uuid.uuid4().hex for _ in range(4)]
    created = []
    try:
        for name in names:
            subprocess.run(["docker", "volume", "create", name], check=True, stdout=subprocess.DEVNULL)
            created.append(name)
        mounts = ["-v", names[0] + ":/var/lib/telegram-bot-api",
                  "-v", names[1] + ":/tmp/telegram-bot-api"]
        subprocess.run(common + mounts + ["--entrypoint", "sh", image, "-ec",
            "printf state > /var/lib/telegram-bot-api/fixture; printf files > /tmp/telegram-bot-api/fixture"], check=True)
        subprocess.run(common + mounts + ["--entrypoint", "sh", image, "-ec",
            'test "$(cat /var/lib/telegram-bot-api/fixture)" = state; test "$(cat /tmp/telegram-bot-api/fixture)" = files'], check=True)
        # Verify the actual server can bind its port as non-root with
        # only these volumes. Synthetic API values, no Bot token and no egress.
        for mode in ([], ["--local"]):
            name = "tg-raw-fixture-" + uuid.uuid4().hex
            run = common[:2] + ["--detach", "--name", name] + common[2:]
            try:
                subprocess.run(run + mounts + [
                    "-e","TELEGRAM_API_ID=12345","-e","TELEGRAM_API_HASH="+"0"*32,
                    "--entrypoint","telegram-bot-api",image,
                    "--dir=/var/lib/telegram-bot-api","--files-dir=/tmp/telegram-bot-api",
                    "--temp-dir=/tmp/telegram-bot-api","--http-port=8081","--verbosity=1",
                ]+mode,check=True,stdout=subprocess.DEVNULL)
                for _ in range(20):
                    result = subprocess.run(["docker","exec",name,"sh","-c",
                        "awk '$2 ~ /:1F91$/ && $4 == \"0A\" {found=1} END {exit !found}' /proc/net/tcp"],
                        stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
                    if result.returncode == 0:
                        break
                    time.sleep(0.25)
                else:
                    raise RuntimeError("offline API server failed to listen")
            finally:
                subprocess.run(["docker","stop","--time","5",name],
                    stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=False)
        # Also prove offline archive/restore to fresh, separate volumes.
        for source,target,path,marker in (
            (names[0],names[2],"/var/lib/telegram-bot-api","state"),
            (names[1],names[3],"/tmp/telegram-bot-api","files"),
        ):
            archive = subprocess.check_output(common + ["-v",source+":"+path+":ro",
                "--entrypoint","tar",image,"-C",path,"-czf","-","."])
            restore = common[:2] + ["-i"] + common[2:]
            subprocess.run(restore + ["-v",target+":"+path,"--entrypoint","tar",image,
                "-C",path,"-xzf","-"],input=archive,check=True)
            data = subprocess.check_output(common + ["-v",target+":"+path+":ro","--entrypoint","cat",
                image,path+"/fixture"],text=True)
            require(data==marker, "restored fixture mismatch")
    finally:
        for name in created:
            subprocess.run(["docker", "volume", "rm", name], check=True, stdout=subprocess.DEVNULL)
    print("Pinned image version and offline listener startup, and both disposable volumes verified across replacement and archive restore.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", action="store_true", help="pull and verify pinned image, disposable volumes only")
    args = parser.parse_args()
    verify_config(config(), False)
    verify_config(config(True), True)
    print("Normal and --local Compose configuration validated with fixture values.")
    if args.runtime:
        runtime()
