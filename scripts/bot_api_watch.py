#!/usr/bin/env python3
"""Read-only, deterministic Telegram Bot API schema review."""
import argparse
import hashlib
import http.client
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

MIRROR = "PaulSonOfLars/telegram-bot-api-spec"
OFFICIAL = "https://core.telegram.org/bots"
LIMIT = 5_000_000
FETCH_DEADLINE_SECS = 30.0
FETCH_RETRIES = 3
CARGO_TIMEOUT_SECS = 300
NAME = re.compile(r"[A-Za-z][A-Za-z0-9_]*\Z")
TYPE_EXPR = re.compile(r"(?:Array of )*[A-Za-z][A-Za-z0-9_]*")
VERSION = re.compile(r"Bot API (\d+\.\d+(?:\.\d+)?)\Z")
SHA = re.compile(r"[a-f0-9]{40}\Z")
PRIMITIVES = {"String", "Integer", "Boolean", "Float", "True", "Int"}
ENUM_INTRO = re.compile(
    r'(?:\balways\s+|\b(?:must be one of|must be|currently one of|one of|can be|may be|either)\s+)'
    r'["\u201c]([a-zA-Z0-9_./-]+)["\u201d]',
    re.I,
)
ENUM_NEXT = re.compile(r'^\s*(?:,\s*(?:or\s+)?|\s+or\s+)["\u201c]([a-zA-Z0-9_./-]+)["\u201d]')
RELEASE_HEADING = re.compile(r"^(?:#{1,6}\s+|\*\*)Bot API\s+(\d+\.\d+(?:\.\d+)?)(?:\*\*)?\s*$", re.M)
OFFICIAL_HEADING = re.compile(r"^\*\*Bot API (\d+\.\d+(?:\.\d+)?)\*\*\s*$")
ENUM_DRIFT_FLAG = "enum_hint changed while source_sha256 is unchanged; review parser change manually"


def require(ok, message):
    if not ok:
        raise ValueError(message)


def strict_loads(raw):
    def pairs(items):
        result = {}
        for key, value in items:
            require(key not in result, "duplicate JSON object key")
            result[key] = value
        return result
    return json.loads(raw, object_pairs_hook=pairs)


def semantic_digest(snapshot):
    payload = {k: v for k, v in snapshot.items() if k not in {"source", "source_sha256"}}
    return hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()


def version_key(version_str):
    parts = [int(p) for p in version_str.split(".")]
    while len(parts) > 2 and parts[-1] == 0:
        parts.pop()
    return tuple(parts)


def _read_bounded(response, deadline):
    content_length = response.headers.get("Content-Length") if getattr(response, "headers", None) else None
    expected = None
    if content_length is not None:
        try:
            expected = int(content_length.strip())
        except ValueError as err:
            raise ValueError("invalid Content-Length header") from err
        require(0 <= expected <= LIMIT, "source exceeded size limit")
    chunks = []
    total = 0
    while True:
        remaining = deadline - time.monotonic()
        require(remaining > 0, "source fetch exceeded deadline")
        chunk = response.read(min(65536, LIMIT - total + 1))
        if not chunk:
            break
        total += len(chunk)
        require(total <= LIMIT, "source exceeded size limit")
        chunks.append(chunk)
    body = b"".join(chunks)
    if expected is not None:
        require(len(body) == expected, f"truncated HTTP response ({len(body)} != {expected})")
    return body


def fetch(url):
    parsed = urllib.parse.urlparse(url)
    require(parsed.scheme == "https", "only HTTPS sources are allowed")
    last_err = None
    for attempt in range(FETCH_RETRIES):
        request = urllib.request.Request(url, headers={"User-Agent": "tg-raw-schema-watch"})
        token = os.environ.get("GITHUB_TOKEN", "")
        if parsed.netloc == "api.github.com" and token:
            request.add_unredirected_header("Authorization", f"Bearer {token}")
        deadline = time.monotonic() + FETCH_DEADLINE_SECS
        try:
            with urllib.request.urlopen(request, timeout=FETCH_DEADLINE_SECS) as response:
                return _read_bounded(response, deadline)
        except urllib.error.HTTPError as err:
            last_err = err
            if err.code not in {429, 500, 502, 503, 504} or attempt + 1 >= FETCH_RETRIES:
                raise
        except (urllib.error.URLError, http.client.HTTPException, TimeoutError, OSError) as err:
            last_err = err
            if attempt + 1 >= FETCH_RETRIES:
                raise
        time.sleep(min(2 ** attempt, 4))
    raise last_err


def strings(value, label, empty=False):
    require(isinstance(value, list) and (empty or bool(value)), f"invalid {label}")
    require(all(isinstance(x, str) and TYPE_EXPR.fullmatch(x) for x in value), f"invalid {label}")
    require(len(value) == len(set(value)), f"duplicate {label}")
    return sorted(value)


def leaf_type(expression):
    return re.sub(r"^(?:Array of )+", "", expression)


def enum_hint_status(field):
    """Recognize explicit choices only; report partial unparsed trailing choices."""
    if field["types"] != ["String"]:
        return [], False
    description = field.get("description", "")
    match = ENUM_INTRO.search(description)
    if not match:
        return [], False
    choices = [match.group(1)]
    rest = description[match.end():]
    while True:
        rest = re.sub(r"^\s*\([^()]*\)", "", rest)
        next_choice = ENUM_NEXT.match(rest)
        if not next_choice:
            break
        choices.append(next_choice.group(1))
        rest = rest[next_choice.end():]
    # Check if an explicit choice list continued with an unparsed quoted literal.
    partial = bool(re.match(r'^\s*(?:,\s*(?:or\s+)?|\s+or\s+)["\u201c]', rest))
    if re.search(r'\balways\s+["\u201c]', description[:match.end()], re.I):
        return sorted(set(choices)), partial
    return (sorted(set(choices)) if len(choices) > 1 else []), partial


def enum_hint(field):
    choices, _ = enum_hint_status(field)
    return choices


def parse_official_version(changelog):
    match = RELEASE_HEADING.search(changelog)
    require(match is not None, "no Bot API release heading found in official changelog")
    require(OFFICIAL_HEADING.fullmatch(match.group(0)) is not None,
            f"unexpected top changelog heading format: {match.group(0)!r}")
    return match.group(1)


def official_symbols(document, kind, min_count=1):
    result = set(re.findall(r"\(/bots/api/" + kind + r"/([a-z0-9_]+)\.md\)", document))
    require(len(result) >= min_count, f"incomplete official {kind} index ({len(result)} < {min_count})")
    return result


def _validate_union_links(types_map):
    declared = set(types_map)
    # parent -> children, built from bare declared object references only.
    graph = {name: set() for name in types_map}
    for name, row in types_map.items():
        # Union variants may be primitives or arrays, including arrays of the union itself.
        for target in row.get("subtypes", []):
            require(target != name and leaf_type(target) in declared | PRIMITIVES,
                    f"invalid subtypes reference {target!r} in {name}")
            if target in declared:
                graph[name].add(target)
        # Inheritance parents must be other declared objects.
        for parent in row.get("subtype_of", []):
            require(parent in declared and parent != name,
                    f"invalid subtype_of reference {parent!r} in {name}")
            graph[parent].add(name)
    state = {}
    for start in sorted(graph):
        if start in state:
            continue
        state[start] = 1
        stack = [(start, iter(sorted(graph[start])))]
        while stack:
            node, children = stack[-1]
            nxt = next(children, None)
            if nxt is None:
                state[node] = 2
                stack.pop()
                continue
            require(state.get(nxt) != 1, f"union inheritance cycle involving {node} -> {nxt}")
            if nxt not in state:
                state[nxt] = 1
                stack.append((nxt, iter(sorted(graph[nxt]))))


def normalize(data, sha, changelog, methods_doc, types_doc, baseline=None):
    require(isinstance(data, dict), "schema must be an object")
    require(isinstance(sha, str) and SHA.fullmatch(sha), "invalid source commit")
    version = VERSION.fullmatch(data.get("version", ""))
    official_version = parse_official_version(changelog)
    require(version and version_key(version.group(1)) == version_key(official_version),
            "mirror and official Bot API versions differ")
    snapshot = {"version": version.group(1), "source": f"https://github.com/{MIRROR}/blob/{sha}/api.json",
                "methods": {}, "types": {}}
    partial_enums = []
    for kind, official in (("methods", methods_doc), ("types", types_doc)):
        rows = data.get(kind)
        require(isinstance(rows, dict) and rows, f"missing {kind}")
        require(all(isinstance(n, str) and NAME.fullmatch(n) for n in rows), f"invalid {kind} names")
        min_count = 1
        if baseline and len(baseline.get(kind, {})) >= 10:
            min_count = max(1, int(0.8 * len(baseline[kind])))
        require(official_symbols(official, kind, min_count=min_count) <= {n.lower() for n in rows},
                f"mirror omits official {kind} symbols")
        for name, row in rows.items():
            require(isinstance(row, dict) and row.get("name") == name, f"invalid {kind} {name}")
            fields = {}
            require(isinstance(row.get("fields", []), list), f"invalid {name} fields")
            for field in row.get("fields", []):
                require(isinstance(field, dict), f"invalid {name} field")
                key = field.get("name")
                require(isinstance(key, str) and NAME.fullmatch(key) and key not in fields,
                        f"invalid or duplicate field in {name}")
                require(type(field.get("required")) is bool, f"invalid required flag in {name}.{key}")
                values = strings(field.get("types"), f"{name}.{key} types")
                hint, partial = enum_hint_status(field)
                if partial:
                    partial_enums.append(f"partial enum wording in {name}.{key}; review manually")
                fields[key] = {"types": values, "required": field["required"]}
                if hint:
                    fields[key]["enum_hint"] = hint
            item = {"fields": fields}
            if kind == "methods":
                item["returns"] = strings(row.get("returns"), f"{name} returns")
            else:
                for key in ("subtypes", "subtype_of"):
                    if key in row:
                        item[key] = strings(row[key], f"{name} {key}")
            snapshot[kind][name] = item
    _validate_union_links(snapshot["types"])
    # Mirror uses standard Bot API primitives plus "True" / "Int" in return types.
    known = set(snapshot["types"]) | PRIMITIVES
    for kind in ("methods", "types"):
        for name, row in snapshot[kind].items():
            references = [t for field in row["fields"].values() for t in field["types"]]
            references.extend(row.get("returns", []))
            for reference in references:
                require(leaf_type(reference) in known, f"unknown type reference in {name}")
    if partial_enums:
        snapshot["_partial_enums"] = sorted(set(partial_enums))
    return snapshot


def _enum_hint_only(entry):
    if entry["change"] != "field" or entry["before"] is None or entry["after"] is None:
        return False
    before, after = ({k: v for k, v in entry[side].items() if k != "enum_hint"}
                     for side in ("before", "after"))
    return before == after


def changes_with_flags(old, new):
    require(version_key(new["version"]) >= version_key(old["version"]),
            "upstream version regressed")
    result = []
    review_flags = list(new.get("_partial_enums", []))
    for kind in ("methods", "types"):
        before, after = old[kind], new[kind]
        if len(after) < 0.9 * len(before):
            review_flags.append(f"suspiciously incomplete {kind} ({len(after)} < 90% of {len(before)})")
        for name in sorted(before.keys() | after.keys()):
            prior, current = before.get(name), after.get(name)
            if prior is None or current is None:
                result.append({"kind": kind, "symbol": name, "change": "added" if prior is None else "removed",
                               "before": prior, "after": current})
                continue
            before_fields, after_fields = prior["fields"], current["fields"]
            if before_fields and (not after_fields or len(after_fields) < 0.5 * len(before_fields)):
                review_flags.append(f"suspicious field loss in {name}")
            for field in sorted(before_fields.keys() | after_fields.keys()):
                a, b = before_fields.get(field), after_fields.get(field)
                if a and a.get("enum_hint") and b and b.get("types") == ["String"] and not b.get("enum_hint"):
                    review_flags.append(f"enum wording changed for {name}.{field}; review manually")
                if a != b:
                    result.append({"kind": kind, "symbol": name, "field": field, "change": "field",
                                   "before": a, "after": b})
            for key in sorted((prior.keys() | current.keys()) - {"fields"}):
                if prior.get(key) != current.get(key):
                    result.append({"kind": kind, "symbol": name, "change": key,
                                   "before": prior.get(key), "after": current.get(key)})
    # Same source bytes but different hints means the parser changed, not the Bot API.
    old_sha, new_sha = old.get("source_sha256"), new.get("source_sha256")
    if old_sha and old_sha == new_sha and result and all(map(_enum_hint_only, result)):
        review_flags.append(ENUM_DRIFT_FLAG)
    return result, sorted(set(review_flags))


def changes(old, new):
    result, review_flags = changes_with_flags(old, new)
    if review_flags:
        raise ValueError("; ".join(review_flags))
    return result


def inventory(root, native=False):
    require(root.is_dir(), f"inventory root does not exist: {root}")
    result = {"methods": set(), "types": set()}
    for path in (root / "payloads").rglob("*.rs"):
        text = path.read_text()
        if native:
            result["methods"].update(m.lower() for m in re.findall(r"pub\s+(\w+)\s+\(\w+Setters\)\s*=>", text))
        else:
            result["methods"].update(m.lower() for m in re.findall(r'pub\s+\w+\s+\(\w+Setters\)\s*=\s*"([A-Za-z0-9_]+)"', text))
    for path in (root / "types").rglob("*.rs"):
        result["types"].update(m.lower() for m in re.findall(r"pub\s+(?:struct|enum|type)\s+(\w+)", path.read_text()))
    require(result["methods"] and result["types"], f"empty inventory extracted from {root}")
    return result


def dump(path, obj):
    path.write_text(json.dumps(obj, sort_keys=True, ensure_ascii=False, indent=2) + "\n")


def dump_snapshot(path, obj):
    # One deterministic line per symbol keeps schema-only PRs reviewable.
    keys = sorted(set(obj) - {"methods", "types"})
    lines = ["{"] + [f"  {json.dumps(key)}: {json.dumps(obj[key], sort_keys=True)}," for key in keys]
    for kind in ("methods", "types"):
        lines.append(f'  "{kind}": {{')
        entries = sorted(obj[kind].items())
        lines.extend(f"    {json.dumps(name)}: {json.dumps(row, sort_keys=True, separators=(',', ':'))}" +
                     ("," if i + 1 < len(entries) else "") for i, (name, row) in enumerate(entries))
        lines.append("  }," if kind == "methods" else "  }")
    path.write_text("\n".join(lines + ["}"]) + "\n")


def report(old, new, delta, raw, native, review_flags=None, inventory_unavailable=False):
    lines = [f"# Bot API {old['version']} to {new['version']}", "",
             f"Source: {new['source']}", "", f"{len(delta)} structural changes.", ""]
    if review_flags:
        lines.append("## Review flags (automatic publishing blocked)")
        lines.append("")
        lines.extend(f"- {flag}" for flag in review_flags)
        lines.append("")
    if inventory_unavailable:
        lines.append("Note: `teloxide-core` compatibility inventory was unavailable during this run; automatic publishing is blocked.")
        lines.append("")
    lines.extend(["Names below are source-code hints only; verify signatures and fields before implementation.", ""])
    fixtures = []
    for entry in delta:
        name, kind = entry["symbol"], entry["kind"]
        hints = [label for label, inv in (("tg-raw", raw), ("teloxide-core", native)) if name.lower() in inv[kind]]
        location = name + ("." + entry["field"] if "field" in entry else "")
        lines.append(f"- `{location}` ({kind}, {entry['change']}; {', '.join(hints) or 'no exact name found'})")
        lines.append(f"  - Before: `{json.dumps(entry['before'], sort_keys=True)}`")
        lines.append(f"  - After: `{json.dumps(entry['after'], sort_keys=True)}`")
        fixtures.append({**entry, "candidate_owners": hints,
                         "verification": "check serialization/deserialization and optional omission against official docs"})
    lines.extend(["", "No Rust code generated. Review changes, then add typed fixtures and implementation."])
    return "\n".join(lines) + "\n", fixtures


def native_source(root):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1"],
        cwd=root, text=True, timeout=CARGO_TIMEOUT_SECS,
    ))
    packages = [p for p in metadata["packages"] if p["name"] == "teloxide-core"]
    require(len(packages) == 1, "expected exactly one resolved teloxide-core")
    return Path(packages[0]["manifest_path"]).parent / "src"


def build_candidate(args, context):
    """Write the candidate; record progress in context for failure diagnostics."""
    context["stage"] = "load-baseline"
    baseline = None if args.bootstrap else strict_loads(args.baseline.read_text())

    context["stage"] = "load-source"
    if args.input_dir:
        sha = (args.input_dir / "sha.txt").read_text().strip()
        context["source_commit"] = sha if SHA.fullmatch(sha) else None
        source = (args.input_dir / "api.json").read_bytes()
        context["source_sha256"] = hashlib.sha256(source).hexdigest()
        changelog, methods, types = ((args.input_dir / x).read_text() for x in ("changelog.md", "official.md", "types.md"))
    else:
        sha = json.loads(fetch(f"https://api.github.com/repos/{MIRROR}/commits/main"))["sha"]
        require(SHA.fullmatch(sha), "invalid mirror commit")
        context["source_commit"] = sha
        source = fetch(f"https://raw.githubusercontent.com/{MIRROR}/{sha}/api.json")
        context["source_sha256"] = hashlib.sha256(source).hexdigest()
        changelog, methods, types = (fetch(f"{OFFICIAL}/{x}").decode() for x in ("api-changelog.md", "api.md", "api/types.md"))

    context["stage"] = "parse-source"
    data = strict_loads(source)
    raw_version = data.get("version") if isinstance(data, dict) else None
    match = VERSION.fullmatch(raw_version) if isinstance(raw_version, str) else None
    context["version"] = match.group(1) if match else None

    context["stage"] = "normalize"
    candidate = normalize(data, sha, changelog, methods, types, baseline=baseline)
    partial_enums = candidate.pop("_partial_enums", [])
    candidate["source_sha256"] = context["source_sha256"]

    context["stage"] = "compare"
    old = candidate if args.bootstrap else baseline
    delta, review_flags = changes_with_flags(old, candidate)
    review_flags = sorted(set(review_flags) | set(partial_enums))
    changed = bool(delta or version_key(old["version"]) != version_key(candidate["version"]))

    context["stage"] = "inventory"
    root = Path(__file__).resolve().parents[1]
    inventory_unavailable = False
    try:
        native = inventory(args.native_src or native_source(root), native=True)
    except (ValueError, OSError, subprocess.SubprocessError) as err:
        inventory_unavailable = True
        native = {"methods": set(), "types": set()}
        review_flags = sorted(set(review_flags) | {f"teloxide-core inventory unavailable: {err}"})
    markdown, fixtures = report(
        old, candidate, delta, inventory(root / "src"), native,
        review_flags=review_flags, inventory_unavailable=inventory_unavailable,
    )

    context["stage"] = "write-candidate"
    args.out.mkdir(parents=True)
    dump_snapshot(args.out / "bot-api.json", candidate)
    dump(args.out / "fixtures.json", fixtures)
    (args.out / "report.md").write_text(markdown)
    publish_allowed = not review_flags and not inventory_unavailable
    dump(args.out / "manifest.json", {
        "changed": changed,
        "publish_allowed": publish_allowed,
        "inventory_unavailable": inventory_unavailable,
        "review_flags": review_flags,
        "version": candidate["version"],
        "semantic_sha256": semantic_digest(candidate),
        "source_sha256": candidate["source_sha256"],
        "source": candidate["source"],
    })
    print(f"Bot API {candidate['version']}: {len(delta)} structural changes; changed={changed}; publish_allowed={publish_allowed}")
    return publish_allowed, review_flags


def write_failure(out, context, error):
    """Leave a diagnostic and nothing the publisher could trust."""
    reason = " ".join(f"{type(error).__name__}: {error}".split())[:2000]
    reason = reason.encode("utf-8", "backslashreplace").decode("utf-8")
    lines = ["# Bot API schema watch failed", "",
             "No trusted candidate was produced; publishing is blocked.", "",
             f"- Stage: {context['stage']}",
             f"- Version: {context['version'] or 'unknown'}",
             f"- Source commit: {context['source_commit'] or 'unknown'}",
             f"- Source SHA-256: {context['source_sha256'] or 'unknown'}",
             "", "Reason:", "", f"    {reason}"]
    try:
        out.mkdir(parents=True, exist_ok=True)
        # Only reached for a directory this run created: drop any partial candidate.
        for name in ("manifest.json", "bot-api.json", "fixtures.json"):
            (out / name).unlink(missing_ok=True)
        dump(out / "failure.json", {**context, "reason": reason})
        (out / "report.md").write_text("\n".join(lines) + "\n")
    except (OSError, ValueError) as write_error:
        print(f"Could not write failure diagnostic: {write_error}", file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, default=Path("schema/bot-api.json"))
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--input-dir", type=Path, help="offline captured api.json, sha.txt and official Markdown")
    parser.add_argument("--native-src", type=Path)
    parser.add_argument("--bootstrap", action="store_true", help="create a reviewed initial candidate, never overwrite baseline")
    args = parser.parse_args()
    # Outside the try block: a pre-existing directory must never be touched.
    require(not args.out.exists(), "output directory already exists")
    context = {"stage": "start", "version": None, "source_commit": None, "source_sha256": None}
    try:
        publish_allowed, review_flags = build_candidate(args, context)
    except Exception as error:
        write_failure(args.out, context, error)
        raise
    # A flagged candidate is complete: keep its report and manifest, but fail the run.
    if not publish_allowed:
        raise ValueError("; ".join(review_flags))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError,
            http.client.HTTPException, RecursionError) as error:
        print(f"Schema watch failed: {error}", file=sys.stderr)
        sys.exit(1)
