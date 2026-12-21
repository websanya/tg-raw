FROM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS build
WORKDIR /src
COPY Cargo.toml ./
COPY src ./src
COPY examples/local-bot/Cargo.toml examples/local-bot/Cargo.lock ./examples/local-bot/
COPY examples/local-bot/src ./examples/local-bot/src
RUN cargo build --release --locked --manifest-path examples/local-bot/Cargo.toml

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
COPY --from=build /src/examples/local-bot/target/release/tg-raw-local-bot-smoke /usr/local/bin/tg-raw-local-bot-smoke
USER 101:101
ENTRYPOINT ["/usr/local/bin/tg-raw-local-bot-smoke"]
