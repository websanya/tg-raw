# Bot API schema watch (#2)

## Specification

A read-only nightly and manually triggered workflow fetches the latest
machine-readable schema, checks its version and symbol coverage against the
official Telegram documentation, normalizes structural data and compares it
with the reviewed snapshot. It writes a candidate snapshot, semantic changes,
compatibility hints and fixture descriptors outside the checkout. The baseline
changes only through review of a PR.

Inputs: official version from api-changelog.md, method/type indexes from
api.md and types.md, and a MIT-licensed JSON mirror pinned to its resolved
commit. The teloxide/tba-parser (MIT or Apache-2.0) is useful for generated
Rust and typed enum schemas, but requires building and running a scraper;
the nightly job does not execute mutable third-party code. The mirror's
10.5 snapshot has 194 methods and 426 types. All symbols in those official
indexes appear in the mirror (the mirror also includes rich-message symbols
not yet listed in the Markdown indexes). Checked getMe -> BotFullInfo,
setMySettings, and ExpandableBlockQuotation.blocks against the November 22
changelog. A complete field-by-field upstream comparison is not claimed.

Normalize names, field type alternatives, required flags, method returns,
union subtypes and parent types, and narrow enum hints from explicit
quoted restrictions. A hint from prose is not a schema guarantee: complex wording can hide a choice, so additions and apparent removals require manual verification against the official field documentation.
Ignore order, prose-only changes, source SHA and dates in semantic diff.
Fail if official/mirror version disagrees, official index symbols are missing,
fields have malformed types/required flags, counts fall sharply, an existing
symbol loses most fields, or a previously recognized enum description becomes
unrecognizable. Legitimate deletions still need manual review. Candidate state
never overwrites the baseline on failure.

Compatibility hints come from actual Rust type/payload names in the resolved
teloxide-core and local tg-raw. Presence of a symbol does not prove support
for a changed signature. Generate review tasks and machine-readable fixture
descriptors, not executable generated Rust. This is the report-first phase of
#2; any generated implementation requires stronger type mapping and review.

## Repository writes

Scheduled runs default to read-only reporting. Optional automatic draft PR
publication requires an explicitly configured fine-grained GitHub credential
with Contents and Pull requests write for this repository and the opt-in
repository variable BOT_API_WATCH_PUBLISH=true. Do not enable the
repository-wide GITHUB_TOKEN create/approve PR setting. No token is needed
for fixture tests. No merge, review approval, release, or production change.

A per-version semantic digest branch and serialized workflow runs prevent duplicate PRs.
If the exact digest already has a PR (including closed), or another PR for
the version is open, leave it intact and surface the candidate artifact; never force push. If an orphan branch exists, fail closed.
Only snapshot, report, and fixture descriptors are changed. A write failure
leaves the reviewed main snapshot intact.
