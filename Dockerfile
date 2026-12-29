# syntax=docker/dockerfile:1
FROM rust:1-slim AS builder
WORKDIR /app
COPY Cargo.toml ./
COPY src ./src
COPY benches ./benches
RUN cargo build --release --bin minidb

FROM debian:bookworm-slim
COPY --from=builder /app/target/release/minidb /usr/local/bin/minidb
VOLUME ["/data"]
ENV MINIDB_DIR=/data
ENTRYPOINT ["minidb"]
