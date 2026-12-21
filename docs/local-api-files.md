# Local Bot API file compatibility (#3)

## Specification

Telegram's official [local server](https://github.com/tdlib/telegram-bot-api#usage)
can return an absolute server-side file path from getFile when started with
--local. The library must not infer permissions from an absolute path.
Keep the existing cloud Download behavior unchanged without the optional
local-api feature. On Unix (Linux/macOS), configure an explicit mapping
from an absolute server root to a mounted absolute local directory. Plain
teloxide Bot users can use the same mapping after getFile; StyledBot exposes
it through its normal Download trait (including Throttle).

- Reject relative local paths, traversal, outside-root paths, symlink
  components, directories, special files, and missing/unreadable files.
  Open the configured root component by component without following links.
  Hold a directory descriptor and open children relative to it with
  O_NOFOLLOW; never validate a canonical path then reopen by name.
- Read only regular files in bounded chunks (64 KiB for the stream).
  No file content or token in diagnostic messages, no writes to the
  source volume. No HTTP fallback for rejected absolute paths. Relative
  cloud paths use the existing native Bot client and endpoint; with the
  feature enabled, ambiguous URL-like or traversal paths are rejected. The
  feature-off path remains unchanged.
- Feature-gated stream errors become DownloadError, allowing I/O errors;
  download_file already uses that type. No type change without local-api.
  The read-only volume and server process are trusted; not a sandbox against
  a privileged host, writable mount replacement, or external hardlink
  creation. Do not mount arbitrary sensitive host directories.
- Upload research: teloxide InputFile::file is multipart and file_id uses
  JSON. InputFile::url with an explicit file URI transmits that URI for
  server-side loading, supported by --local. Use only a trusted path known
  to the server. No automatic URI substitution, no arbitrary user paths,
  no file copy or upload to a real server as part of this PR.
- Test actual Download/getFile through synthetic HTTP for relative paths,
  same mapped volume for absolute paths, both Download entry points, no
  configured mapping, invalid paths/symlinks and bounded large file reads.
  Exercise Throttle, regular and styled file uploads and URI serialization
  without real tokens. Polling and webhook are transport-independent, and
  are not changed. Real 2000 MB upload/migration needs a separate test bot
  and server credentials, not synthetic proof.

## Usage

Enable `local-api` and configure the server-visible root and the bot's
read-only volume mount.

```rust,no_run
# use tg_raw::{LocalFileMapping, StyledBot};
# fn setup(bot: StyledBot) -> std::io::Result<()> {
let files = LocalFileMapping::new("/var/lib/telegram-bot-api", "/mnt/bot-api")?;
let bot = bot.with_local_files(files);
// bot.download_file(&file.path, &mut destination).await?;
# Ok(())
# }
```

A plain Bot can call `files.open_download(&file.path).await?` after getFile.
The server root is a POSIX path, and the mounted root must be a real,
non-symlink absolute directory. On macOS use its real path (for example
/private/tmp instead of /tmp). Explicitly configure a narrow volume root,
ideally read-only for the bot. Never map filesystem root. On platforms with
non-POSIX paths the optional feature is unavailable; the cloud client works
as before.


## Confirmed by the mock tests

The explicit file URI and file_id are sent as single JSON requests with
styled buttons. Real local file attachments previously serialized to
"attach://..." and incorrectly took that same JSON path (the file bytes were
not sent). The media adaptor now falls back to native multipart for any attach
reference, including an animation thumbnail even when the main media is a
file ID or URI. This regression test runs even without the local-api feature;
the multipart fallback does not inject new style fields.

Tested both Download entry points against real loopback HTTP and a mapped
temporary directory, with and without Throttle. A sparse 24 MiB fixture
streams in chunks of at most 64 KiB; this is not a real 2000 MB server upload.
The feature's HTTP path preserves typed status errors while removing URLs
from their diagnostics. Root and path symlinks, including links inside the
root, are rejected. The root descriptor remains pinned if its pathname is
replaced. For separate processes use a dedicated per-bot, read-only volume.

For explicit, trusted server-local uploads use the existing teloxide API:

```rust,no_run
# use teloxide::prelude::*;
# use teloxide::types::InputFile;
# async fn send(bot: Bot, chat_id: ChatId) -> Result<(), Box<dyn std::error::Error>> {
let uri = url::Url::from_file_path("/var/lib/telegram-bot-api/example.jpg")
    .map_err(|_| std::io::Error::other("invalid server-local path"))?;
bot.send_photo(chat_id, InputFile::url(uri)).await?;
# Ok(())
# }
```

The server must see that path. Do not pass an arbitrary user-supplied path.
The bot-side download mapping does not authorize or validate the remote
server's filesystem for uploads. Ordinary InputFile::file remains multipart.
