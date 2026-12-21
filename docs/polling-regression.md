# Polling compatibility specification (issue #5)

## Scope

Exercise teloxide 0.17's real `Polling` listener through `StyledBot` and an
isolated HTTP Bot API stub. Apply `recover_update` as a consumer would. Test
`parse_update_tolerant` separately at the raw webhook JSON boundary. No
Telegram credentials, external service, database, or changes to bot deployments.

## Acceptance criteria

- A batch with two ordinary messages around an unsupported update keeps the
  order, IDs, and text of both messages. The unsupported event remains an
  explicit error; the next request acknowledges the last (highest in an ordered batch) ID plus one.
- Known text with a new entity and video without optional MIME type are tested
  for actual content, not merely the outer `UpdateKind::Message` variant.
  Distinguish upstream loss of raw content from a recoverable error.
- A deliberately repeated batch does not repeat the example handler's business
  action. Deduplication belongs to the consumer, not an exactly-once guarantee
  from tg-raw. The next batch still arrives.
- A missing or wrongly typed ID causes a typed polling error and backoff (no
  invented acknowledgement); subsequent valid responses resume delivery.
- A raw webhook with an unknown event, new entity, or missing MIME type is
  handled independently of polling offsets. A missing or wrongly typed ID is rejected.
- The example records unsupported update IDs and error categories, never
  formats raw payloads or credentials. All network tests have a local endpoint,
  explicit deadline, finite response script, and observable request offsets.

## Non-goals

No new polling engine, persistent deduplication, webhook HTTP server, support
for arbitrary future message types, or deployment changes. The initial failing
test motivated the fix below; the final tests must assert actual contents.

## Baseline and results

The initial strict text assertion failed on the original StyledBot
implementation. Teloxide-core 0.13.0 deserializes a message using an untagged
enum with `MessageKind::Empty` as its last variant. Its HTTP response decoder
restores raw JSON only for `UpdateKind::Error`. By the time `recover_update`
sees an empty message, the original content is unavailable.

| Fixture | Before fix (native teloxide polling) | Fixed StyledBot polling |
| --- | --- | --- |
| Unsupported top-level update | Explicit Error, ID retained | Original raw Error, ID retained; offset advances |
| Poll with unknown explanation entity | Raw Error then recover_update | Poll with explanation and known entity intact |
| Text with an unknown entity | MessageKind::Empty; text and entities lost | Text and known entity intact |
| Video without mime_type | MessageKind::Empty; video lost | Video and file ID intact, MIME absent |
| Missing / wrongly typed ID | InvalidJson, retry | Redacted InvalidJson, retry at previous offset |
| Negative, fractional or overflow ID | Not tested in baseline | Redacted InvalidJson, no partial batch |

Raw webhook JSON still preserves the known text, entity and video in the same
synthetic fixtures; an unknown event has an explicit Error, and missing/string
IDs fail. Plain teloxide Bot polling is unchanged. The fix is limited to
the known sanitization cases, not arbitrary future message fields.

### Logging and retry

The fixture handler records only an unsupported-update category and update ID.
The default teloxide dispatcher logs the raw value of `UpdateKind::Error`.
Those values remain available for extension handlers, so consumers that
require redacted logs should intercept unsupported updates before dispatch.
The adapted getUpdates request replaces InvalidJson details with a fixed
diagnostic; native typed API errors remain unchanged.

The retry test supplies a 100 ms backoff through the actual listener builder
and checks request timestamps at a previously acknowledged nonzero offset.
A persistently malformed ID remains a retryable batch error; no offset is
guessed. The bounded test supplies a subsequent valid batch. Replay
deduplication in the example is in memory only, not durable across restarts.

Run the suite with `cargo test --test polling --all-features`.

## Fix specification

Route `StyledBot::get_updates` through the inner teloxide Bot's native
`JsonRequest` with the original GetUpdates payload (including its timeout
hint) and a raw JSON array output. Sanitize each update before deserializing
the typed result, instead of attempting recovery after content has been lost.

- Keep teloxide's own Polling engine, request client, endpoint, typed API
  errors, and offset/limit/timeout/allowed_updates setters. Preserve send and
  send_ref behavior (including reuse) and Throttle<StyledBot>.
- Preserve the original value for unsupported top-level update kinds, unrecognized message content (`MessageKind::Empty`), and parse errors with valid IDs so existing
  guest-message and stopped-generation extractors remain usable.
- Reject missing, duplicate (`"update_id"` appearing more than once in the same JSON object), non-integer, negative or out-of-range update IDs as InvalidJson
  before returning any partial batch. Zero remains accepted as before; the
  maximum accepted ID is i32::MAX - 1 so the next offset fits in i32.
  Do not invent offsets or silently discard unknown events.
- Replace invalid-JSON error details at this boundary with redacted
  diagnostics (fixed `"invalid update_id"` for ID failures, or `classify`/`line`/`column` without raw body). Preserve native typed API errors such as 429 RetryAfter and
  409 TerminatedByOtherGetUpdates.
- Require recovered text, known entities, video/file ID and optional MIME
  field on actual polling. The raw webhook contract stays unchanged. Test
  raw extension extraction, normal updates, wrong IDs, graceful shutdown,
  replay, setters and errors; use synthetic loopback only.

The concrete GetUpdates associated request type changes from teloxide's
JsonRequest<GetUpdates> to StyledRequest<GetUpdates>. Requester, HasPayload,
and IntoFuture remain usable, as does dereference to the original payload;
callers explicitly naming the previous concrete type need to update. No change to a plain teloxide::Bot, deployment, release,
or upstream dependency.

### Verification

In all-features builds the strict polling content test uses
`Throttle<StyledBot>`; without default features it uses StyledBot directly.
The request compatibility test also checks the separately configured inner
Bot endpoint, native API errors, negative drop-pending offset, limit,
timeout and allowed_updates, request reuse, wrong result shape and malformed
JSON. Synthetic guest and stopped-generation events keep their original raw
fields. A maximum safe update ID advances the final offset to i32::MAX.
