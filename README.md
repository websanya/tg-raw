# tg-raw

[![CI](https://github.com/websanya/tg-raw/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/websanya/tg-raw/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/websanya/tg-raw)](https://github.com/websanya/tg-raw/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-green)](LICENSE)

`tg-raw` adds Telegram Bot API features to Rust bots that use `teloxide 0.17`. It shares the bot's HTTP client and forbids unsafe code.

[SlovoBot Pro](https://github.com/websanya/slovobot-pro) and [Ironscribe](https://github.com/websanya/ironscribe) both use this crate. Each bot keeps its own database, application state and UI text.

## Features

- **Bot API 10.5 Styled Buttons (`buttons`):**
  - `ButtonStyle` (`primary`, `success`, `danger`), `ButtonRole` (`primary`, `confirm`, `destructive`, `active_tab`, `neutral`), `ButtonStylePreset` (`default`, `minimal`, `off`), `DisabledButton`, and serde-ready `ButtonTheme` (presets + optional role overrides + optional Premium/Fragment `icon_custom_emoji_id` map).
  - `strip_leading_emoji` (Unicode grapheme-aware, safe for ZWJ, flags, CJK, and emoji-only labels).
  - JSON decorators for `InlineKeyboardMarkup`, `ReplyKeyboardMarkup`, `answerInlineQuery`, and `savePreparedInlineMessage`.
- **Transparent `teloxide` Adaptor (`StyledBot`):**
  - Implements `teloxide::requests::Requester` and `teloxide::net::Download`.
  - Wraps `teloxide::Bot` inside `Throttle<StyledBot>` so Telegram rate limits stay intact and every message goes out in a single HTTP request (including `file_id`/`url` media with buttons).
  - Automatic circuit-breaker fallback: if Telegram returns `400` rejecting `icon_custom_emoji_id`, `StyledBot` disables custom icons until restart and retries once with the original Unicode emoji text restored.
- **Raw Bot API Client (`TgRaw`):**
  - `sendMessage` with Bot API 10.2+ `ephemeral_message_parameters`, `editEphemeralMessageText`, `deleteEphemeralMessage`, `sendMessageDraft` (Bot API 10.5 native `"Thinking..."` placeholder), `getChatMember`, `setChatMemberTag`.
  - Redacted token (`RedactedToken`), redirect-free HTTP/2 client builder (`build_telegram_http_client`), typed `teloxide::ApiError` decoding, `429 -> RetryAfter`, and `migrate_to_chat_id` mapping.
- **Tolerant Update Parser:** `sanitize_update_json`, `parse_update_tolerant`, and `recover_update` for Bot API 10.x fields unknown to `teloxide 0.17`. `StyledBot::get_updates` sanitizes raw JSON before teloxide deserializes the batch, preserving messages with newer entities or missing optional MIME type. Unsupported update kinds and unrecognized message content (`MessageKind::Empty`) keep the original JSON in `UpdateKind::Error` for extension handlers (note: teloxide's default `Dispatcher` logs `UpdateKind::Error` payloads, so intercept them before dispatch if user content must stay out of logs). **Breaking change (0.4.0):** `StyledBot`'s `Requester::GetUpdates` associated type changed from `JsonRequest<GetUpdates>` to `StyledRequest<GetUpdates>` (prefer `<StyledBot as Requester>::GetUpdates`). With a plain teloxide Bot, `recover_update` cannot recover content already discarded as `MessageKind::Empty`. See [polling compatibility tests](docs/polling-regression.md).
- **Local Bot API files (optional Unix `local-api`):** Explicit server-to-volume mapping, read-only streamed downloads and no symlink traversal. See [local file setup](docs/local-api-files.md) and the [isolated Docker Compose smoke example](examples/local-bot/README.md).

## Usage

Add this dependency to `Cargo.toml`.

```toml
[dependencies]
tg-raw = { git = "https://github.com/websanya/tg-raw.git", tag = "v0.4.0", features = ["throttle", "rich"] }
```

Try the default button theme in `src/main.rs`. This example runs locally without a bot token.

```rust
use tg_raw::{ButtonRole, ButtonStyle, ButtonTheme};

fn main() {
    let theme = ButtonTheme::default();
    let delete = theme.resolve(ButtonRole::Destructive, None);
    assert_eq!(delete.style, Some(ButtonStyle::Danger));
}
```

In an existing bot, use `BotApi10Ext` with the same payload setter pattern as `teloxide`.

```rust
use std::time::Duration;
use teloxide::types::{ChatId, ParseMode, UserId};
use tg_raw::payloads::setters::*;
use tg_raw::{BotApi10Ext, DraftId, EphemeralMessageParameters};

// Native "Thinking..." draft / streaming (private chats)
bot.send_message_draft(ChatId(uid), DraftId::new(42).unwrap())
    .text("")
    .timeout(Duration::from_secs(4))
    .await?;

// Ephemeral group reply visible only to one user (with automatic StyledBot button styling)
let sent = bot
    .send_ephemeral_message(EphemeralMessageParameters::for_user(UserId(uid)), "<b>Only for you</b>")
    .chat_id(chat_id)
    .parse_mode(ParseMode::Html)
    .reply_markup(kb)
    .await?;

// Member tag (Bot API 9.5+)
bot.set_chat_member_tag(chat_id, UserId(uid)).tag("токсик").await?;
```

Wrap `teloxide::Bot` inside `Throttle<StyledBot>`:

```rust
use std::sync::Arc;
use teloxide::adaptors::throttle::Limits;
use teloxide::prelude::*;
use tg_raw::{ButtonAppearance, ButtonPolicy, ButtonRole, ButtonTheme, StyledBot, TgRaw};

struct MyPolicy(ButtonTheme);

impl ButtonPolicy for MyPolicy {
    fn button_appearance(&self, btn: &serde_json::Value, _is_group: bool) -> ButtonAppearance {
        let data = btn.get("callback_data").and_then(|v| v.as_str()).unwrap_or("");
        let role = if data.starts_with("del:") {
            ButtonRole::Destructive
        } else {
            ButtonRole::Neutral
        };
        self.0.resolve(role, None)
    }

    fn icons_enabled(&self) -> bool {
        self.0.has_icons()
    }
}
```

---

[Support tg-raw on Boosty](https://boosty.to/websanya)

## License

MIT


## Tracking Bot API changes

The [schema watch](docs/bot-api-watch.md) compares a reviewed Bot API snapshot
with the current official changelog and JSON mirror. It produces a semantic
diff, compatibility hints and fixture descriptors before any implementation.
Nightly reporting needs no bot token; draft PR publication is opt-in.
