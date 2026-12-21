FROM rust:1.100.1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS build
WORKDIR /src
COPY Cargo.toml ./
COPY src ./src
COPY examples/local-bot/Cargo.toml examples/local-bot/Cargo.lock ./examples/local-bot/
COPY examples/local-bot/src ./examples/local-bot/src
RUN cargo build --release --locked --manifest-path examples/local-bot/Cargo.toml

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
COPY --from=build /src/examples/local-bot/target/release/tg-raw-local-bot-smoke /usr/local/bin/tg-raw-local-bot-smoke
USER 101:101
ENTRYPOINT ["/usr/local/bin/tg-raw-local-bot-smoke"]
