# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS builder
WORKDIR /app

# Limit parallel jobs for constrained VPS hosts (2 vCPU / 4 GiB RAM)
ENV CARGO_BUILD_JOBS=2 \
    CARGO_NET_RETRY=5

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=duckapi-target,target=/app/target \
    cargo build --release --locked && \
    cp /app/target/release/duckapi /app/duckapi

FROM debian:bookworm-slim
WORKDIR /app

RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/* && \
    useradd --system --no-create-home appuser && \
    mkdir -p /data && \
    chown -R appuser:appuser /app /data

COPY --from=builder --chown=appuser:appuser /app/duckapi /app/duckapi

USER appuser

ENV PORT=8080 \
    DATABASE_PATH=/data/gateway.db \
    RUST_LOG=info

EXPOSE 8080

CMD ["/app/duckapi"]
