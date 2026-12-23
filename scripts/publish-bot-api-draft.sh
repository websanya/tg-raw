#!/usr/bin/env bash
# Run only from a clean default-branch checkout after validated report generation.
set -euo pipefail

out=${1:?candidate directory required}
repo=${2:?owner/repo required}
mode=${3:---dry-run}
if [[ "$mode" != --dry-run && "$mode" != --publish ]]; then
    echo "Invalid mode: $mode (expected --dry-run or --publish)" >&2
    exit 1
fi
if [[ ! "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]]; then
    echo "Invalid repository format: $repo" >&2
    exit 1
fi

read -r version fingerprint < <(python3 -I -c '
import hashlib, json, re, sys
from pathlib import Path

manifest_path, snapshot_path = Path(sys.argv[1]), Path(sys.argv[2])
for path in (manifest_path, snapshot_path):
    if not path.is_file() or path.is_symlink():
        sys.exit(f"Invalid candidate file: {path}")

d = json.loads(manifest_path.read_text())
if not isinstance(d, dict):
    sys.exit("manifest.json must be an object")
v = d.get("version")
h = d.get("semantic_sha256")
changed = d.get("changed")
publish_allowed = d.get("publish_allowed", True)
review_flags = d.get("review_flags", [])

if type(changed) is not bool:
    sys.exit("manifest.json changed must be a boolean")
if type(publish_allowed) is not bool:
    sys.exit("manifest.json publish_allowed must be a boolean")
if not isinstance(review_flags, list):
    sys.exit("manifest.json review_flags must be a list")
if not isinstance(v, str) or not re.fullmatch(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?", v):
    sys.exit("manifest.json has invalid version")
if not isinstance(h, str) or not re.fullmatch(r"[a-f0-9]{64}", h):
    sys.exit("manifest.json has invalid semantic_sha256")
if not publish_allowed or review_flags:
    sys.exit("publishing blocked by review_flags")

snap = json.loads(snapshot_path.read_text())
if not isinstance(snap, dict) or snap.get("version") != v:
    sys.exit("candidate bot-api.json version does not match manifest.json")
semantic = {k: val for k, val in snap.items() if k not in {"source", "source_sha256"}}
computed = hashlib.sha256(json.dumps(semantic, sort_keys=True).encode()).hexdigest()
if computed != h:
    sys.exit("candidate bot-api.json digest does not match manifest.json")

print(v if changed else "unchanged", h)
' "$out/manifest.json" "$out/bot-api.json")

if [[ "$version" == unchanged ]]; then
    echo "No semantic change."
    exit 0
fi

branch="automation/bot-api-$version-${fingerprint:0:16}"
existing=$(gh pr list --repo "$repo" --base main --head "$branch" --state all --limit 1 --json number --jq 'length')
if [[ "$existing" != 0 ]]; then
    echo "PR already exists for $version and this fingerprint; candidate report retained."
    exit 0
fi

open=$(gh pr list --repo "$repo" --base main --state open --search "head:automation/bot-api-$version-" --limit 100 --json headRefName --jq "[.[] | select(.headRefName | startswith(\"automation/bot-api-$version-\"))] | length")
if [[ "$open" != 0 ]]; then
    echo "An open PR already exists for $version; candidate report retained."
    exit 0
fi

remote=$(git ls-remote --heads origin "refs/heads/$branch")
create_pr() {
    gh pr create --repo "$repo" --base main --head "$branch" --draft \
        --title "Review Bot API $version schema" \
        --body "Review the semantic diff in schema/review.md and fixture descriptors in schema/review-fixtures.json. No generated Rust or release. Check changed signatures, tests and compatibility before merging."
}

if [[ -n "$remote" ]]; then
    if [[ "$mode" == --dry-run ]]; then
        echo "Branch exists without an identifiable PR; would verify and recover or fail closed." >&2
        exit 1
    fi
    git fetch origin main
    git fetch origin "refs/heads/$branch"
    changed_files=$(git diff --name-only origin/main...FETCH_HEAD | sort)
    expected_files=$(printf '%s\n' schema/bot-api.json schema/review-fixtures.json schema/review.md | sort)
    if [[ "$changed_files" != "$expected_files" ]]; then
        echo "Branch exists with unexpected files; inspect manually." >&2
        exit 1
    fi
    remote_snap=$(git show FETCH_HEAD:schema/bot-api.json)
    python3 -I -c '
import hashlib, json, sys
expected_hash, expected_version = sys.argv[1], sys.argv[2]
snap = json.loads(sys.stdin.read())
if not isinstance(snap, dict) or snap.get("version") != expected_version:
    sys.exit("Orphan branch snapshot version mismatch")
semantic = {k: val for k, val in snap.items() if k not in {"source", "source_sha256"}}
computed = hashlib.sha256(json.dumps(semantic, sort_keys=True).encode()).hexdigest()
if computed != expected_hash:
    sys.exit("Orphan branch snapshot digest mismatch")
' "$fingerprint" "$version" <<<"$remote_snap"
    create_pr
    exit 0
fi

if [[ "$mode" == --dry-run ]]; then
    echo "Would create draft PR from $branch."
    exit 0
fi

status_out=$(git status --porcelain)
if [[ -n "$status_out" ]]; then
    echo "Working tree is not clean; refusing to publish." >&2
    exit 1
fi
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    origin_url=$(git remote get-url origin)
    if [[ "$origin_url" != "https://github.com/$repo" && "$origin_url" != "https://github.com/$repo.git" ]]; then
        echo "Unexpected origin remote URL: $origin_url" >&2
        exit 1
    fi
fi

git fetch origin main
head_sha=$(git rev-parse HEAD)
fetch_sha=$(git rev-parse FETCH_HEAD)
if [[ "$head_sha" != "$fetch_sha" ]]; then
    echo "HEAD does not match origin/main; refusing to publish." >&2
    exit 1
fi

git switch -c "$branch"
cp "$out/bot-api.json" schema/bot-api.json
cp "$out/fixtures.json" schema/review-fixtures.json
cp "$out/report.md" schema/review.md
git add -- schema/bot-api.json schema/review-fixtures.json schema/review.md

staged_files=$(git diff --cached --name-only | sort)
expected_files=$(printf '%s\n' schema/bot-api.json schema/review-fixtures.json schema/review.md | sort)
if [[ "$staged_files" != "$expected_files" ]]; then
    echo "Unexpected staged files; refusing to commit." >&2
    exit 1
fi

git -c user.name='Bot API watch' -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
    commit -m "docs: review Bot API $version schema" -- schema/bot-api.json schema/review-fixtures.json schema/review.md
git push origin "HEAD:refs/heads/$branch"
create_pr
