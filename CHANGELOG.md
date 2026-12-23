# Changelog

All notable changes to this project are documented in this file.

## [0.4.0] - 2026-12-24

### Added

- Optional `local-api` feature for Unix that maps server paths to bot volumes and serves files read-only (#8, closes #3)
- `local-api` reads resolve through `openat` to block symlink traversal, stream file bytes instead of buffering the whole file, and flush cloud downloads before returning (#8, closes #3)
- Isolated Docker Compose smoke example for a local Bot API 10.5 server under `examples/local-bot` (#9, closes #4)
- Bot API schema monitor with a reviewed `schema/bot-api.json` snapshot and an opt-in draft-PR workflow (#7, closes #2)

### Changed

- `StyledBot::get_updates` sanitizes raw update JSON before teloxide deserializes the batch, rejects duplicate `update_id` values, and keeps `MessageKind::Empty` content as original JSON inside `UpdateKind::Error` (#6, closes #5)
- The `Requester::GetUpdates` associated type on `StyledBot` changed from `JsonRequest<GetUpdates>` to `StyledRequest<GetUpdates>` (breaking); prefer `<StyledBot as Requester>::GetUpdates` (#6, closes #5)

## [0.3.0] - 2026-12-19

- Added `BotCommandExt` for command menus, `BotFullInfo` and `SetMySettings`, guest mode, and `SendPollExt` for Bot API 10.x polls
- Added rich messages and `TableSpec`

## [0.2.0] - 2026-12-19

- Added teloxide-idiomatic types, payloads, and setters for Bot API 10.2–10.5
- Added `BotApi10Ext` for the payload setter pattern

## [0.1.0] - 2026-12-19

- Initial release, a teloxide shim built around `StyledBot` and `ButtonTheme`
