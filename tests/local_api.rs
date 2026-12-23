use futures_util::StreamExt as _;
use serde_json::{Value, json};
#[cfg(all(feature = "local-api", unix))]
use std::{
    io::{Seek, SeekFrom, Write},
    os::unix::fs::symlink,
};
use std::{sync::Arc, time::Duration};
use teloxide::{
    Bot, DownloadError,
    net::Download as _,
    payloads::{SendAnimationSetters as _, SendPhotoSetters as _},
    requests::Requester as _,
    types::{ChatId, FileId, InlineKeyboardButton, InlineKeyboardMarkup, InputFile},
};
#[cfg(all(feature = "local-api", unix))]
use tg_raw::LocalFileMapping;
use tg_raw::{
    ButtonAppearance, ButtonPolicy, ButtonStyle, NoopButtonPolicy, NoopObserver, StyledBot, TgRaw,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

#[cfg(all(feature = "local-api", unix))]
const ROOT: &str = "/server-volume";
const TOKEN: &str = "123456789:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn bot_at(endpoint: &str, policy: Arc<dyn ButtonPolicy>) -> StyledBot {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let inner = Bot::with_client(TOKEN, client.clone()).set_api_url(endpoint.parse().unwrap());
    let raw = TgRaw::new(client, endpoint, TOKEN, Arc::new(NoopObserver));
    StyledBot::new(inner, raw, policy)
}

async fn mock_api(responses: Vec<String>) -> (String, JoinHandle<Vec<(String, Vec<u8>)>>) {
    mock_status(responses.into_iter().map(|body| ("200 OK", body)).collect()).await
}

async fn mock_status(
    responses: Vec<(&'static str, String)>,
) -> (String, JoinHandle<Vec<(String, Vec<u8>)>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, response) in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut reader = tokio::io::BufReader::new(&mut socket);
            let mut request = String::new();
            reader.read_line(&mut request).await.unwrap();
            let mut line = String::new();
            let mut length = 0;
            let mut chunked = false;
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((key, value)) = line.split_once(':') {
                    if key.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                    if key.eq_ignore_ascii_case("transfer-encoding") {
                        chunked = value.trim().eq_ignore_ascii_case("chunked");
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).await.unwrap();
            if chunked {
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                    let n =
                        usize::from_str_radix(line.trim().split(';').next().unwrap(), 16).unwrap();
                    if n == 0 {
                        break;
                    }
                    let mut chunk = vec![0; n];
                    reader.read_exact(&mut chunk).await.unwrap();
                    body.extend(chunk);
                    let mut crlf = [0; 2];
                    reader.read_exact(&mut crlf).await.unwrap();
                    assert_eq!(&crlf, b"\r\n");
                }
            }
            requests.push((request, body));
            socket.write_all(format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            ).as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        }
        requests
    });
    (endpoint, task)
}

#[cfg(all(feature = "local-api", unix))]
fn file_response(path: &str) -> String {
    json!({"ok":true,"result":{"file_id":"fixture","file_unique_id":"unique","file_path":path}})
        .to_string()
}

fn msg_response() -> String {
    json!({"ok":true,"result":{"message_id":1,"date":1795500000,"chat":{"id":123,"type":"private","first_name":"Test"},"text":"fixture"}}).to_string()
}

#[cfg(all(feature = "local-api", unix))]
#[tokio::test]
async fn get_file_absolute_and_relative_keep_same_native_endpoint() {
    timeout(Duration::from_secs(10), async {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        std::fs::create_dir(base.join("photos")).unwrap();
        std::fs::write(base.join("photos/local.jpg"), b"local data").unwrap();
        let (endpoint, server) = mock_api(vec![
            file_response("/server-volume/photos/local.jpg"),
            file_response("photos/cloud.jpg"),
            "cloud data".into(),
            "cloud data".into(),
        ])
        .await;
        let mapping = LocalFileMapping::new(ROOT, &base).unwrap();
        let styled =
            bot_at(&endpoint, Arc::new(NoopButtonPolicy)).with_local_files(mapping.clone());
        #[cfg(feature = "throttle")]
        let styled = {
            let (bot, worker) = teloxide::adaptors::Throttle::new(styled, Default::default());
            tokio::spawn(worker);
            bot
        };
        let local = styled.get_file(FileId("fixture".into())).await.unwrap();
        let mut local_data = Vec::new();
        styled
            .download_file(&local.path, &mut local_data)
            .await
            .unwrap();
        assert_eq!(local_data, b"local data");
        let mut local_stream = styled.download_file_stream(&local.path);
        assert_eq!(
            local_stream.next().await.unwrap().unwrap().as_ref(),
            b"local data"
        );
        assert!(local_stream.next().await.is_none());
        let mut plain = mapping.open_download(&local.path).await.unwrap();
        let mut plain_data = Vec::new();
        plain.read_to_end(&mut plain_data).await.unwrap();
        assert_eq!(plain_data, b"local data");
        let remote = styled.get_file(FileId("fixture".into())).await.unwrap();
        let mut remote_data = Vec::new();
        styled
            .download_file(&remote.path, &mut remote_data)
            .await
            .unwrap();
        assert_eq!(remote_data, b"cloud data");
        let mut streamed = styled.download_file_stream(&remote.path);
        assert_eq!(
            streamed.next().await.unwrap().unwrap().as_ref(),
            b"cloud data"
        );
        assert!(streamed.next().await.is_none());
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 4);
        assert!(requests[0].0.starts_with("POST "));
        assert!(requests[1].0.contains("/GetFile "));
        assert!(requests[2].0.starts_with("GET "));
        assert!(requests[2].0.contains("photos%2Fcloud.jpg"));
        assert_eq!(requests[2].0, requests[3].0);
    })
    .await
    .expect("getFile test timed out");
}

#[cfg(all(feature = "local-api", unix))]
#[tokio::test]
async fn rejected_paths_never_fall_back_to_http_or_leak_tokens() {
    timeout(Duration::from_secs(10), async {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        std::fs::create_dir(base.join("root")).unwrap();
        std::fs::create_dir(base.join("root/directory")).unwrap();
        std::fs::write(base.join("private"), b"private fixture").unwrap();
        std::fs::write(base.join("root/valid"), b"public fixture").unwrap();
        symlink(base.join("private"), base.join("root/link")).unwrap();
        symlink(&base, base.join("root/intermediate")).unwrap();
        symlink(base.join("root"), base.join("root-link")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(base.join("root/pipe"))
                .status()
                .unwrap()
                .success()
        );
        symlink(base.join("root/valid"), base.join("root/inside-link")).unwrap();
        std::fs::write(base.join("root/тест file"), b"unicode fixture").unwrap();
        assert!(LocalFileMapping::new(ROOT, base.join("root-link")).is_err());
        assert!(LocalFileMapping::new("/", base.join("root")).is_err());
        assert!(LocalFileMapping::new(ROOT, "/").is_err());
        let mapping = LocalFileMapping::new(ROOT, base.join("root")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let bot = bot_at(&endpoint, Arc::new(NoopButtonPolicy)).with_local_files(mapping.clone());
        let paths = [
            "/server-volume/../private",
            "/server-volume-other/valid",
            "/server-volume",
            "//server-volume//valid",
            "/server-volume/./valid",
            "/server-volume/valid/",
            "/server-volume/link",
            "/server-volume/inside-link",
            "/server-volume/intermediate/private",
            "/server-volume/pipe",
            "/server-volume/directory",
            "/server-volume/missing-123456789:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "https://example.invalid/file",
            "../private",
            "%2e%2e/private",
        ];
        for path in paths {
            let mut data = Vec::new();
            let err = bot.download_file(path, &mut data).await.unwrap_err();
            assert!(matches!(&err, DownloadError::Io(_)));
            assert!(!format!("{err} {err:?}").contains(TOKEN));
            assert!(data.is_empty());
            let mut stream = bot.download_file_stream(path);
            let err = stream.next().await.unwrap().unwrap_err();
            assert!(matches!(&err, DownloadError::Io(_)));
            assert!(!format!("{err} {err:?}").contains(TOKEN));
            assert!(stream.next().await.is_none());
        }
        let no_mapping = bot_at(&endpoint, Arc::new(NoopButtonPolicy));
        assert!(matches!(
            no_mapping
                .download_file("/server-volume/valid", &mut Vec::new())
                .await,
            Err(DownloadError::Io(_))
        ));
        let mut unicode = Vec::new();
        bot.download_file("/server-volume/тест file", &mut unicode)
            .await
            .unwrap();
        assert_eq!(unicode, b"unicode fixture");
        // The original root descriptor remains anchored even when its pathname changes.
        std::fs::rename(base.join("root"), base.join("original")).unwrap();
        std::fs::create_dir(base.join("root")).unwrap();
        std::fs::write(base.join("root/valid"), b"replacement").unwrap();
        let mut file = mapping.open_download("/server-volume/valid").await.unwrap();
        let mut data = Vec::new();
        file.read_to_end(&mut data).await.unwrap();
        assert_eq!(data, b"public fixture");
        assert!(
            timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    })
    .await
    .expect("path rejection test timed out");
}

#[cfg(all(feature = "local-api", unix))]
#[tokio::test]
async fn streams_file_above_cloud_download_limit_in_bounded_chunks() {
    timeout(Duration::from_secs(10), async {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let size = 24 * 1024 * 1024;
        let mut file = std::fs::File::create(base.join("large")).unwrap();
        file.set_len(size).unwrap();
        file.write_all(b"first").unwrap();
        file.seek(SeekFrom::End(-4)).unwrap();
        file.write_all(b"last").unwrap();
        drop(file);
        let mapping = LocalFileMapping::new(ROOT, &base).unwrap();
        let bot =
            bot_at("http://127.0.0.1:1", Arc::new(NoopButtonPolicy)).with_local_files(mapping);
        let mut stream = bot.download_file_stream("/server-volume/large");
        let mut count = 0u64;
        let mut chunks = 0;
        let mut tail = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.unwrap();
            assert!(chunk.len() <= 64 * 1024);
            if chunks == 0 {
                assert_eq!(&chunk[..5], b"first");
            }
            tail = chunk[chunk.len().saturating_sub(4)..].to_vec();
            chunks += 1;
            count += chunk.len() as u64;
        }
        assert_eq!(count, size);
        assert_eq!(tail, b"last");
        assert!(chunks > 1);
    })
    .await
    .expect("large stream test timed out");
}

struct Policy;
impl ButtonPolicy for Policy {
    fn button_appearance(&self, _: &Value, _: bool) -> ButtonAppearance {
        ButtonAppearance::default().with_style(Some(ButtonStyle::Success))
    }
}

#[tokio::test]
async fn explicit_file_uri_multipart_and_file_id_keep_native_upload_semantics() {
    timeout(Duration::from_secs(10), async {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upload.txt");
        std::fs::write(&path, b"multipart fixture").unwrap();
        let (endpoint, server) = mock_api(vec![
            msg_response(),
            msg_response(),
            msg_response(),
            msg_response(),
            msg_response(),
        ])
        .await;
        let styled = bot_at(&endpoint, Arc::new(Policy));
        let markup = InlineKeyboardMarkup::new([[InlineKeyboardButton::callback("ok", "fixture")]]);
        let uri = url::Url::parse("file:///server-volume/fixture%20space.jpg").unwrap();
        // Native ordinary upload with an explicit server-known file URI.
        styled
            .inner()
            .send_photo(ChatId(123), InputFile::url(uri.clone()))
            .await
            .unwrap();
        styled
            .send_photo(ChatId(123), InputFile::url(uri))
            .reply_markup(markup.clone())
            .await
            .unwrap();
        styled
            .send_photo(ChatId(123), InputFile::file_id(FileId("fixture-id".into())))
            .reply_markup(markup.clone())
            .await
            .unwrap();
        styled
            .send_photo(ChatId(123), InputFile::file(&path))
            .reply_markup(markup.clone())
            .await
            .unwrap();
        styled
            .send_animation(
                ChatId(123),
                InputFile::file_id(FileId("animation-id".into())),
            )
            .thumbnail(InputFile::file(&path))
            .reply_markup(markup)
            .await
            .unwrap();
        let requests = server.await.unwrap();
        assert_eq!(requests.len(), 5);
        assert!(
            requests[..4]
                .iter()
                .all(|(line, _)| line.contains("/SendPhoto ") || line.contains("/sendPhoto "))
        );
        assert!(
            requests[4].0.contains("/SendAnimation ") || requests[4].0.contains("/sendAnimation ")
        );
        assert!(String::from_utf8_lossy(&requests[4].1).contains("multipart fixture"));
        assert!(String::from_utf8_lossy(&requests[4].1).contains("animation-id"));
        assert!(
            String::from_utf8_lossy(&requests[0].1)
                .contains("file:///server-volume/fixture%20space.jpg")
        );
        let styled_uri: Value = serde_json::from_slice(&requests[1].1).unwrap();
        assert_eq!(
            styled_uri["photo"],
            "file:///server-volume/fixture%20space.jpg"
        );
        assert_eq!(
            styled_uri["reply_markup"]["inline_keyboard"][0][0]["style"],
            "success"
        );
        let styled_id: Value = serde_json::from_slice(&requests[2].1).unwrap();
        assert_eq!(styled_id["photo"], "fixture-id");
        assert!(String::from_utf8_lossy(&requests[3].1).contains("multipart fixture"));
    })
    .await
    .expect("upload serialization test timed out");
}

#[tokio::test]
async fn cloud_download_flushes_buffered_destination_and_redacts_http_errors() {
    timeout(Duration::from_secs(10), async {
        let (endpoint, server) = mock_status(vec![
            ("200 OK", "buffered cloud bytes".into()),
            ("404 Not Found", "not found".into()),
            ("404 Not Found", "not found".into()),
        ])
        .await;
        let bot = bot_at(&endpoint, Arc::new(NoopButtonPolicy));
        let mut inner = Vec::new();
        {
            let mut buffered = tokio::io::BufWriter::new(&mut inner);
            bot.download_file("photos/buffered.bin", &mut buffered)
                .await
                .unwrap();
        }
        assert_eq!(inner, b"buffered cloud bytes");

        let path = "photos/private-file";
        let err = bot.download_file(path, &mut Vec::new()).await.unwrap_err();
        assert!(matches!(
            &err,
            DownloadError::Network(e) if e.status() == Some(reqwest::StatusCode::NOT_FOUND)
        ));
        let debug = format!("{err} {err:?}");
        assert!(!debug.contains(TOKEN) && !debug.contains(path) && !debug.contains("private-file"));

        let err = bot
            .download_file_stream(path)
            .next()
            .await
            .unwrap()
            .unwrap_err();
        assert!(matches!(
            &err,
            DownloadError::Network(e) if e.status() == Some(reqwest::StatusCode::NOT_FOUND)
        ));
        let debug = format!("{err} {err:?}");
        assert!(!debug.contains(TOKEN) && !debug.contains(path) && !debug.contains("private-file"));
        assert_eq!(server.await.unwrap().len(), 3);
    })
    .await
    .expect("HTTP flush/redaction test timed out");
}
