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
for arbitrary future message types, or production retries. If teloxide
discards content before recovery, document the exact limitation and the
smallest follow-up approach; do not claim a green test proves recovery.

## Confirmed on teloxide 0.17.0 / teloxide-core 0.13.0

| Fixture | Polling + recover_update | Raw webhook parser |
| --- | --- | --- |
| Unsupported top-level update | Explicit Error, ID retained; offset advances | Explicit Error, ID retained |
| New entity on an otherwise valid top-level Poll | Raw Error recovered to Poll with known fields and entities intact | Poll with explanation and known entity intact |
| Text with an unknown entity | MessageKind::Empty; text and all entities lost | Text and known entity intact |
| Video without mime_type | MessageKind::Empty; video lost | Video and file ID intact |
| Missing / string-valued update ID | InvalidJson and retry with backoff; offset unchanged | Parse error |

The initial strict text assertion failed, and both fixtures produced empty messages.
The integration test now characterizes this specific upstream limitation (it
will need updating when the pinned SDK changes). It still checks that the
following message arrives and that the server receives the advanced offset.

Teloxide-core deserializes a message using an untagged enum with
`MessageKind::Empty` as its last variant. Its HTTP response decoder restores
raw JSON only for `UpdateKind::Error`. By the time `recover_update` sees an
empty message, the original content is unavailable. The webhook parser has
the raw JSON before deserialization, so it can sanitize these same fixtures.

A minimal follow-up is to preserve raw JSON for affected content-bearing
messages in teloxide-core's getUpdates response decoder, without treating
genuinely empty/inaccessible messages as errors. Alternatively, an opt-in
tg-raw GetUpdates request could deserialize the raw array and sanitize each
item before converting to the teloxide type. Keep teloxide's polling engine,
offset, long-poll timeout and RetryAfter contract. Both approaches need their
own compatibility tests; this PR does not change request behavior.

### Logging and retry

The fixture handler records only an unsupported-update category and update ID.
The default teloxide dispatcher logs the raw value of `UpdateKind::Error`;
`RequestError::InvalidJson` can also contain the raw response. Consumers that
require redacted logs should intercept unsupported updates before dispatch
and report a fixed error category rather than formatting the error or payload.

The retry test supplies a 100 ms backoff through the actual listener builder
and checks request timestamps at a previously acknowledged nonzero offset.
A persistently missing or wrongly typed ID remains a retryable upstream batch
error; no offset is guessed. Numeric ID bounds and default backoff timing are
not tested. The bounded test supplies a subsequent valid batch. Replay
deduplication in the example is in memory only, not durable across restarts.

Run the suite with `cargo test --test polling --all-features`.
