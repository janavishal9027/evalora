# syntax=docker/dockerfile:1

FROM rust:1.100-trixie AS build
WORKDIR /src

# Installs the toolchain named in the file.
COPY rust-toolchain.toml ./
RUN rustup toolchain install

COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    set -eu; \
    cargo build --release --locked --package evalora-server; \
    mkdir /out; \
    cp target/release/evalora-server /out/

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --no-create-home --shell /usr/sbin/nologin evalora \
    && install -d -o evalora -g evalora /data
COPY LICENSE NOTICE /app/
COPY --from=build /out /app
WORKDIR /app
USER evalora
ENV BIND_ADDR=0.0.0.0:8080 STORAGE_DIR=/data
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=5s --start-period=20s CMD ["curl", "-fsS", "http://127.0.0.1:8080/readyz"]
CMD ["/app/evalora-server"]
