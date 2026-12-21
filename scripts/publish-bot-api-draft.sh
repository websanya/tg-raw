#!/usr/bin/env bash
# Run only from a clean default-branch checkout after validated report generation.
set -euo pipefail

out=${1:?candidate directory required}
repo=${2:?owner/repo required}
mode=${3:---dry-run}
[[ "$mode" == --dry-run || "$mode" == --publish ]]
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]]
read -r version fingerprint < <(python3 -c 'import json,sys,re; d=json.load(open(sys.argv[1])); v=d["version"]; h=d["semantic_sha256"]; assert re.fullmatch(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?", v) and re.fullmatch(r"[a-f0-9]{64}",h); print(v if d["changed"] else "unchanged", h)' "$out/manifest.json")
if [[ "$version" == unchanged ]]; then
    echo "No semantic change."
    exit 0
fi
branch="automation/bot-api-$version-${fingerprint:0:16}"
existing=$(gh pr list --repo "$repo" --head "$branch" --state all --limit 1 --json number --jq 'length')
if [[ "$existing" != 0 ]]; then
    echo "PR already exists for $version and this fingerprint; candidate report retained."
    exit 0
fi
open=$(gh pr list --repo "$repo" --state open --limit 100 --json headRefName --jq "[.[] | select(.headRefName | startswith(\"automation/bot-api-$version-\"))] | length")
if [[ "$open" != 0 ]]; then
    echo "An open PR already exists for $version; candidate report retained."
    exit 0
fi
remote=$(git ls-remote --heads origin "refs/heads/$branch")
if [[ -n "$remote" ]]; then
    echo "Branch exists without an identifiable PR; inspect manually." >&2
    exit 1
fi
if [[ "$mode" == --dry-run ]]; then
    echo "Would create draft PR from $branch."
    exit 0
fi
[[ -z "$(git status --porcelain)" ]]
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
    [[ "$(git remote get-url origin)" == "https://github.com/$repo" || "$(git remote get-url origin)" == "https://github.com/$repo.git" ]]
fi
git fetch origin main
[[ "$(git rev-parse HEAD)" == "$(git rev-parse FETCH_HEAD)" ]]
git switch -c "$branch"
cp "$out/bot-api.json" schema/bot-api.json
cp "$out/fixtures.json" schema/review-fixtures.json
cp "$out/report.md" schema/review.md
git add schema/bot-api.json schema/review-fixtures.json schema/review.md
git -c user.name='Bot API watch' -c user.email='41898282+github-actions[bot]@users.noreply.github.com' commit -m "docs: review Bot API $version schema"
git push origin "HEAD:refs/heads/$branch"
gh pr create --repo "$repo" --base main --head "$branch" --draft \
    --title "Review Bot API $version schema" \
    --body "Review the semantic diff in schema/review.md and fixture descriptors in schema/review-fixtures.json. No generated Rust or release. Check changed signatures, tests and compatibility before merging."
