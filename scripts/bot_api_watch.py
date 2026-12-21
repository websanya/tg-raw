#!/usr/bin/env python3
"""Read-only, deterministic Telegram Bot API schema review."""
import argparse
import hashlib
import json
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

MIRROR = "PaulSonOfLars/telegram-bot-api-spec"
OFFICIAL = "https://core.telegram.org/bots"
LIMIT = 5_000_000
NAME = re.compile(r"[A-Za-z][A-Za-z0-9_]*\Z")
VERSION = re.compile(r"Bot API (\d+\.\d+(?:\.\d+)?)\Z")
SHA = re.compile(r"[a-f0-9]{40}\Z")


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


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "tg-raw-schema-watch"})
    with urllib.request.urlopen(request, timeout=30) as response:
        body = response.read(LIMIT + 1)
    require(len(body) <= LIMIT, "source exceeded size limit")
    return body


def strings(value, label, empty=False):
    require(isinstance(value, list) and (empty or bool(value)), f"invalid {label}")
    require(all(isinstance(x, str) and re.fullmatch(r"(?:Array of )*[A-Za-z][A-Za-z0-9_]*", x) for x in value), f"invalid {label}")
    require(len(value) == len(set(value)), f"duplicate {label}")
    return sorted(value)


def enum_hint(field):
    """Recognize explicit choices only; never infer enums from arbitrary quotes."""
    if field["types"] != ["String"]:
        return []
    description = field.get("description", "")
    match = re.search(
        r'(?:\balways\s+|\b(?:must be one of|can be|may be|either)\s+)"([a-zA-Z0-9_]+)"',
        description, re.I,
    )
    if not match:
        return []
    if re.search(r'\balways\s+"', description[:match.end()], re.I):
        return [match.group(1)]
    # Only the explicit choice run, ignoring explanatory parentheses.
    choices = [match.group(1)]
    rest = description[match.end():]
    while True:
        rest = re.sub(r"^\s*\([^()]*\)", "", rest)
        next_choice = re.match(r'^\s*(?:,\s*(?:or\s+)?|\s+or\s+)"([a-zA-Z0-9_]+)"', rest)
        if not next_choice:
            break
        choices.append(next_choice.group(1))
        rest = rest[next_choice.end():]
    return sorted(set(choices)) if len(choices) > 1 else []


def official_symbols(document, kind):
    result = set(re.findall(r"\(/bots/api/" + kind + r"/([a-z0-9_]+)\.md\)", document))
    require(len(result) > 0, f"empty official {kind} index")
    return result


def normalize(data, sha, changelog, methods_doc, types_doc):
    require(isinstance(data, dict), "schema must be an object")
    require(isinstance(sha, str) and SHA.fullmatch(sha), "invalid source commit")
    version = VERSION.fullmatch(data.get("version", ""))
    official_version = re.search(r"^\*\*Bot API (\d+\.\d+(?:\.\d+)?)\*\*$", changelog, re.M)
    require(version and official_version and version.group(1) == official_version.group(1),
            "mirror and official Bot API versions differ")
    snapshot = {"version": version.group(1), "source": f"https://github.com/{MIRROR}/blob/{sha}/api.json",
                "methods": {}, "types": {}}
    for kind, official in (("methods", methods_doc), ("types", types_doc)):
        rows = data.get(kind)
        require(isinstance(rows, dict) and rows, f"missing {kind}")
        require(all(isinstance(n, str) and NAME.fullmatch(n) for n in rows), f"invalid {kind} names")
        require(official_symbols(official, kind) <= {n.lower() for n in rows},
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
                hint = enum_hint(field)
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
    known = set(snapshot["types"]) | {"String", "Integer", "Boolean", "Float", "True", "Int"}
    for kind in ("methods", "types"):
        for name, row in snapshot[kind].items():
            references = [t for field in row["fields"].values() for t in field["types"]]
            for key in ("returns", "subtypes", "subtype_of"):
                references.extend(row.get(key, []))
            for reference in references:
                leaf = re.sub(r"^(?:Array of )+", "", reference)
                require(leaf in known, f"unknown type reference in {name}")
    return snapshot


def changes(old, new):
    require(tuple(map(int, new["version"].split("."))) >= tuple(map(int, old["version"].split("."))),
            "upstream version regressed")
    result = []
    for kind in ("methods", "types"):
        before, after = old[kind], new[kind]
        require(len(after) >= 0.9 * len(before), f"suspiciously incomplete {kind}")
        for name in sorted(before.keys() | after.keys()):
            prior, current = before.get(name), after.get(name)
            if prior is None or current is None:
                result.append({"kind": kind, "symbol": name, "change": "added" if prior is None else "removed",
                               "before": prior, "after": current})
                continue
            before_fields, after_fields = prior["fields"], current["fields"]
            if before_fields:
                require(after_fields and len(after_fields) >= 0.5 * len(before_fields),
                        f"suspicious field loss in {name}")
            for field in sorted(before_fields.keys() | after_fields.keys()):
                a, b = before_fields.get(field), after_fields.get(field)
                if a and a.get("enum_hint") and b:
                    require(b.get("enum_hint"), f"enum wording changed for {name}.{field}; review manually")
                if a != b:
                    result.append({"kind": kind, "symbol": name, "field": field, "change": "field",
                                   "before": a, "after": b})
            for key in sorted((prior.keys() | current.keys()) - {"fields"}):
                if prior.get(key) != current.get(key):
                    result.append({"kind": kind, "symbol": name, "change": key,
                                   "before": prior.get(key), "after": current.get(key)})
    return result


def inventory(root, native=False):
    result = {"methods": set(), "types": set()}
    for path in (root / "payloads").glob("*.rs"):
        text = path.read_text()
        if native:
            result["methods"].update(m.lower() for m in re.findall(r"pub\s+(\w+)\s+\(\w+Setters\)\s*=>", text))
        else:
            result["methods"].update(m.lower() for m in re.findall(r'pub\s+\w+\s+\(\w+Setters\)\s*=\s*"([A-Za-z0-9_]+)"', text))
    for path in (root / "types").glob("*.rs"):
        result["types"].update(m.lower() for m in re.findall(r"pub\s+(?:struct|enum|type)\s+(\w+)", path.read_text()))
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


def report(old, new, delta, raw, native):
    lines = [f"# Bot API {old['version']} to {new['version']}", "",
             f"Source: {new['source']}", "", f"{len(delta)} structural changes.", "",
             "Names below are source-code hints only; verify signatures and fields before implementation.", ""]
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
        ["cargo", "metadata", "--format-version", "1"], cwd=root, text=True))
    packages = [p for p in metadata["packages"] if p["name"] == "teloxide-core"]
    require(len(packages) == 1, "expected exactly one resolved teloxide-core")
    return Path(packages[0]["manifest_path"]).parent / "src"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, default=Path("schema/bot-api.json"))
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--input-dir", type=Path, help="offline captured api.json, sha.txt and official Markdown")
    parser.add_argument("--native-src", type=Path)
    parser.add_argument("--bootstrap", action="store_true", help="create a reviewed initial candidate, never overwrite baseline")
    args = parser.parse_args()
    require(not args.out.exists(), "output directory already exists")
    if args.input_dir:
        sha = (args.input_dir / "sha.txt").read_text().strip()
        source = (args.input_dir / "api.json").read_bytes()
        changelog, methods, types = ((args.input_dir / x).read_text() for x in ("changelog.md", "official.md", "types.md"))
    else:
        sha = json.loads(fetch(f"https://api.github.com/repos/{MIRROR}/commits/main"))["sha"]
        require(SHA.fullmatch(sha), "invalid mirror commit")
        source = fetch(f"https://raw.githubusercontent.com/{MIRROR}/{sha}/api.json")
        changelog, methods, types = (fetch(f"{OFFICIAL}/{x}").decode() for x in ("api-changelog.md", "api.md", "api/types.md"))
    candidate = normalize(strict_loads(source), sha, changelog, methods, types)
    candidate["source_sha256"] = hashlib.sha256(source).hexdigest()
    old = candidate if args.bootstrap else strict_loads(args.baseline.read_text())
    delta = changes(old, candidate)
    changed = bool(delta or old["version"] != candidate["version"])
    root = Path(__file__).resolve().parents[1]
    native = inventory(args.native_src or native_source(root), native=True)
    markdown, fixtures = report(old, candidate, delta, inventory(root / "src"), native)
    args.out.mkdir(parents=True)
    dump_snapshot(args.out / "bot-api.json", candidate)
    dump(args.out / "fixtures.json", fixtures)
    (args.out / "report.md").write_text(markdown)
    digest = hashlib.sha256(json.dumps({k:v for k,v in candidate.items() if k not in {"source", "source_sha256"}},
                                      sort_keys=True).encode()).hexdigest()
    dump(args.out / "manifest.json", {"changed": changed, "version": candidate["version"],
                                      "semantic_sha256": digest, "source_sha256": hashlib.sha256(source).hexdigest(),
                                      "source": candidate["source"]})
    print(f"Bot API {candidate['version']}: {len(delta)} structural changes; changed={changed}")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError) as error:
        print(f"Schema watch failed: {error}", file=sys.stderr)
        sys.exit(1)
