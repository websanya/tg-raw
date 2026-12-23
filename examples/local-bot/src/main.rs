use std::{env, sync::Arc, time::Duration};

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt as _;
use teloxide::{
    Bot,
    net::Download as _,
    requests::Requester as _,
    types::{AllowedUpdate, ChatId, Message, Update, UpdateKind},
    update_listeners::{Polling, UpdateListener, webhooks},
};
use tg_raw::{
    BotApi10Ext as _, LocalFileMapping, NoopButtonPolicy, NoopObserver, StyledBot, TgRaw,
};

const FILE_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Ping,
    Raw,
    File,
}

fn command_for(msg: &Message, chat: ChatId) -> Option<Command> {
    if msg.chat.id != chat {
        return None;
    }
    match (msg.text(), msg.caption(), msg.document().is_some()) {
        (Some("/ping"), _, _) => Some(Command::Ping),
        (Some("/raw"), _, _) => Some(Command::Raw),
        (_, Some("/file"), true) => Some(Command::File),
        _ => None,
    }
}

fn required(name: &str) -> Result<String> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("required environment variable {name} is missing"))
}

async fn process(bot: &StyledBot, chat: ChatId, update: Update) -> Result<()> {
    let update = tg_raw::recover_update(update);
    let UpdateKind::Message(msg) = update.kind else {
        return Ok(());
    };
    let reply = match command_for(&msg, chat) {
        Some(Command::Ping) => "pong".to_owned(),
        Some(Command::Raw) => {
            bot.get_me_full_info()
                .await
                .map_err(|_| anyhow!("raw getMe failed"))?;
            "raw getMe OK".to_owned()
        }
        Some(Command::File) => {
            let Some(document) = msg.document() else {
                return Ok(());
            };
            if document.file.size == 0 || u64::from(document.file.size) > FILE_LIMIT {
                "test file exceeds 32 MiB limit or size is unknown".to_owned()
            } else {
                let file = bot
                    .get_file(document.file.id.clone())
                    .await
                    .map_err(|_| anyhow!("getFile failed"))?;
                if file.size == 0 || u64::from(file.size) > FILE_LIMIT {
                    "test file exceeds 32 MiB limit or size is unknown".to_owned()
                } else {
                    let mut size = 0u64;
                    let mut stream = bot.download_file_stream(&file.path);
                    while let Some(chunk) = stream.next().await {
                        let chunk = chunk.map_err(|_| anyhow!("file read failed"))?;
                        size += chunk.len() as u64;
                        if size > FILE_LIMIT {
                            break;
                        }
                    }
                    if size > FILE_LIMIT {
                        "test file exceeds 32 MiB limit".to_owned()
                    } else {
                        format!("getFile OK ({size} bytes)")
                    }
                }
            }
        }
        None => return Ok(()),
    };
    bot.send_message(chat, reply)
        .await
        .map_err(|_| anyhow!("sendMessage failed"))?;
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        if let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = term.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn polling_conflict(error: &teloxide::RequestError) -> bool {
    matches!(
        error,
        teloxide::RequestError::Api(
            teloxide::ApiError::TerminatedByOtherGetUpdates | teloxide::ApiError::CantGetUpdates
        )
    )
}

async fn consume<L: UpdateListener>(
    mut listener: L,
    bot: &StyledBot,
    chat: ChatId,
    conflict: impl Fn(&L::Err) -> bool,
) -> Result<()> {
    let stop = listener.stop_token();
    let mut stream = Box::pin(listener.as_stream());
    let signal = shutdown();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            item = stream.next() => match item {
                Some(Ok(update)) => {
                    if let Err(err) = process(bot, chat, update).await {
                        eprintln!("smoke command failed: {err}");
                    }
                }
                Some(Err(error)) if conflict(&error) => bail!("another consumer is polling this test token; stopping without acknowledging further updates"),
                Some(Err(_)) => eprintln!("update delivery failed; listener handles retry"),
                None => bail!("update listener stopped unexpectedly"),
            },
            _ = &mut signal => {
                stop.stop();
                break;
            }
        }
    }
    // Drain queued updates and let the listener send its final acknowledgement.
    let drained = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(update) = stream.next().await {
            if let Ok(update) = update
                && let Err(err) = process(bot, chat, update).await
            {
                eprintln!("smoke command failed during shutdown: {err}");
            }
        }
    })
    .await;
    if drained.is_err() {
        eprintln!("listener shutdown deadline reached");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let token = required("BOT_TOKEN")?;
    let endpoint = required("BOT_API_URL")?;
    let chat = ChatId(
        required("TEST_CHAT_ID")?
            .parse()
            .map_err(|_| anyhow!("invalid TEST_CHAT_ID"))?,
    );
    let mode = env::var("BOT_MODE").unwrap_or_else(|_| "polling".to_owned());
    let http = tg_raw::telegram_http_client_builder(None)
        .map_err(|_| anyhow!("HTTP client failed"))?
        .no_proxy()
        .build()
        .map_err(|_| anyhow!("HTTP client failed"))?;
    let url = endpoint
        .parse()
        .map_err(|_| anyhow!("invalid BOT_API_URL"))?;
    let inner = Bot::with_client(token.clone(), http.clone()).set_api_url(url);
    let raw = TgRaw::new(http, endpoint, token, Arc::new(NoopObserver));
    let mut bot = StyledBot::new(inner, raw, Arc::new(NoopButtonPolicy));
    let local_root = env::var("LOCAL_SERVER_ROOT").ok().filter(|v| !v.is_empty());
    let local_mount = env::var("LOCAL_MOUNT_ROOT").ok().filter(|v| !v.is_empty());
    let local = match (local_root, local_mount) {
        (Some(root), Some(mount)) => {
            bot = bot.with_local_files(
                LocalFileMapping::new(root, mount)
                    .map_err(|_| anyhow!("cannot open the configured read-only files volume"))?,
            );
            true
        }
        (None, None) => false,
        _ => bail!("both local mapping variables are required"),
    };
    if mode != "polling" && !(mode == "webhook" && local) {
        bail!("BOT_MODE must be polling or webhook with the local overlay");
    }

    // Compose startup order is not readiness. Retry with a bounded delay.
    let mut ready = false;
    for _ in 0..15 {
        if bot.get_me_full_info().await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    if !ready {
        bail!("Bot API did not become ready");
    }

    match mode.as_str() {
        "polling" => {
            bot.delete_webhook()
                .await
                .map_err(|_| anyhow!("cannot clear test bot webhook"))?;
            let listener = Polling::builder(bot.clone())
                .timeout(Duration::from_secs(10))
                .allowed_updates(vec![AllowedUpdate::Message])
                .build();
            consume(listener, &bot, chat, polling_conflict).await?;
        }
        "webhook" => {
            // --local allows this private HTTP endpoint. Teloxide generates
            // and verifies a random webhook secret for this listener.
            let options = webhooks::Options::new(
                "0.0.0.0:8080".parse()?,
                "http://bot:8080/telegram".parse()?,
            );
            let listener = webhooks::axum(bot.clone(), options)
                .await
                .map_err(|_| anyhow!("cannot register test bot webhook"))?;
            consume(listener, &bot, chat, |_| false).await?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message(id: i64, text: &str) -> Message {
        // Explicitly synthetic fixture; deserialize via the library.
        let raw = format!(
            r#"{{"update_id":1,"message":{{"message_id":1,"date":1795500000,"chat":{{"id":{id},"type":"private","first_name":"test"}},"text":"{text}"}}}}"#
        );
        let value = raw.parse::<serde_json::Value>().unwrap();
        let UpdateKind::Message(msg) = tg_raw::parse_update_tolerant(value).unwrap().kind else {
            panic!("expected message")
        };
        msg
    }
    #[test]
    fn only_explicit_smoke_commands_in_test_chat() {
        assert!(polling_conflict(&teloxide::RequestError::Api(
            teloxide::ApiError::TerminatedByOtherGetUpdates
        )));
        assert_eq!(
            command_for(&message(5, "/ping"), ChatId(5)),
            Some(Command::Ping)
        );
        assert_eq!(
            command_for(&message(5, "/raw"), ChatId(5)),
            Some(Command::Raw)
        );
        assert_eq!(command_for(&message(6, "/ping"), ChatId(5)), None);
        assert_eq!(command_for(&message(5, "hello"), ChatId(5)), None);
    }
    #[tokio::test]
    async fn smoke_commands_use_real_client_only_for_the_authorized_chat() {
        use serde_json::{Value, json};
        use tokio::{
            io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url=format!("http://{}",listener.local_addr().unwrap());
            let response = json!({"ok":true,"result":{"message_id":1,"date":1795500000,
                "chat":{"id":5,"type":"private","first_name":"test"},"text":"fixture"}}).to_string();
            let server=tokio::spawn(async move {
                let mut requests=Vec::new();
                for body in [
                    response.clone(),
                    json!({"ok":true,"result":{"id":99,"first_name":"Test"}}).to_string(),
                    response.clone(),
                    json!({"ok":true,"result":{"file_id":"fixture","file_unique_id":"unique","file_path":"docs/a.txt","file_size":10}}).to_string(),
                    "test bytes".to_owned(), response.clone(), response,
                ] {
                    let (mut socket,_)=listener.accept().await.unwrap();
                    let mut reader=tokio::io::BufReader::new(&mut socket);
                    let mut request=String::new();
                    reader.read_line(&mut request).await.unwrap();
                    let mut line=String::new();
                    let mut len=0;
                    loop {
                        line.clear(); assert_ne!(reader.read_line(&mut line).await.unwrap(),0);
                        if line=="\r\n" {break;}
                        if let Some((key,value))=line.split_once(':') && key.eq_ignore_ascii_case("content-length") {
                            len=value.trim().parse::<usize>().unwrap();
                        }
                    }
                    let mut payload=vec![0;len];
                    reader.read_exact(&mut payload).await.unwrap();
                    requests.push((request,payload));
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
                    socket.shutdown().await.unwrap();
                }
                requests
            });
            let client=tg_raw::telegram_http_client_builder(None).unwrap().no_proxy().build().unwrap();
            let bot=StyledBot::new(Bot::with_client("fixture-only",client.clone()).set_api_url(url.parse().unwrap()),
                TgRaw::new(client,url,"fixture-only",Arc::new(NoopObserver)),Arc::new(NoopButtonPolicy));
            let update=|id,text| Update{id:teloxide::types::UpdateId(1),kind:UpdateKind::Message(message(id,text))};
            process(&bot,ChatId(5),update(6,"/ping")).await.unwrap();
            process(&bot,ChatId(5),update(5,"/ping")).await.unwrap();
            process(&bot,ChatId(5),update(5,"/raw")).await.unwrap();
            let document=tg_raw::parse_update_tolerant(json!({"update_id":2,"message":{
                "message_id":2,"date":1795500000,"chat":{"id":5,"type":"private","first_name":"test"},
                "document":{"file_id":"fixture","file_unique_id":"unique","file_size":10},"caption":"/file"
            }})).unwrap();
            process(&bot,ChatId(5),document).await.unwrap();
            let oversized=tg_raw::parse_update_tolerant(json!({"update_id":3,"message":{
                "message_id":3,"date":1795500000,"chat":{"id":5,"type":"private","first_name":"test"},
                "document":{"file_id":"fixture","file_unique_id":"unique","file_size":33554433},"caption":"/file"
            }})).unwrap();
            process(&bot,ChatId(5),oversized).await.unwrap();
            let requests=server.await.unwrap();
            assert_eq!(requests.len(),7);
            let parse=|index:usize|serde_json::from_slice::<Value>(&requests[index].1).unwrap();
            assert_eq!(parse(0)["text"],"pong");
            assert!(requests[1].0.to_lowercase().contains("/getme "));
            assert_eq!(parse(2)["text"],"raw getMe OK");
            assert!(requests[3].0.to_lowercase().contains("/getfile "));
            assert!(requests[4].0.starts_with("GET "));
            assert_eq!(parse(5)["text"],"getFile OK (10 bytes)");
            assert_eq!(parse(6)["text"],"test file exceeds 32 MiB limit or size is unknown");
        }).await.expect("smoke API fixture timed out");
    }
    #[tokio::test]
    async fn private_webhook_requires_the_secret_header() {
        use axum::{
            body::Body,
            http::{Request, StatusCode},
        };
        use teloxide::update_listeners::AsUpdateStream as _;
        use tower::ServiceExt as _;
        let options = webhooks::Options::new(
            "127.0.0.1:8080".parse().unwrap(),
            "http://bot:8080/telegram".parse().unwrap(),
        )
        .secret_token("test-only-secret".into());
        let (mut listener, _stop, router) = webhooks::axum_no_setup(options);
        let fixture=serde_json::json!({"update_id":42,"message":{
            "message_id":1,"date":1795500000,"chat":{"id":5,"type":"private","first_name":"test"},"text":"/ping"
        }}).to_string();
        let request = |header: &str| {
            Request::builder()
                .method("POST")
                .uri("/telegram")
                .header("X-Telegram-Bot-Api-Secret-Token", header)
                .body(Body::from(fixture.clone()))
                .unwrap()
        };
        let rejected = router
            .clone()
            .oneshot(request("wrong-secret"))
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
        let accepted = router
            .clone()
            .oneshot(request("test-only-secret"))
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        let mut stream = Box::pin(listener.as_stream());
        let update = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(update.id.0, 42);
        let UpdateKind::Message(msg) = update.kind else {
            panic!("expected message")
        };
        assert_eq!(command_for(&msg, ChatId(5)), Some(Command::Ping));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), stream.next())
                .await
                .is_err()
        );
    }
}
