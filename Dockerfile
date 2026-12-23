# syntax=docker/dockerfile:1

FROM rust:1.100-trixie AS build
ARG TARGETARCH
ARG DX_VERSION=0.7.12
WORKDIR /src

# The Dioxus CLI, which builds the web app.
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) name=dx-x86_64-unknown-linux-gnu ;; \
      arm64) name=dx-aarch64-unknown-linux-gnu ;; \
      *) echo "Unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    cd /tmp; \
    release="https://github.com/DioxusLabs/dioxus/releases/download/v$DX_VERSION"; \
    curl -fsSLO "$release/$name.tar.gz"; \
    curl -fsSLO "$release/$name.sha256"; \
    sha256sum --check --ignore-missing "$name.sha256"; \
    tar -xzf "$name.tar.gz" -C /usr/local/bin; \
    rm "$name".*

# Installs the toolchain and the WebAssembly target named in the file.
COPY rust-toolchain.toml ./
RUN rustup toolchain install

COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    set -eu; \
    export CARGO_TARGET_DIR=/src/target; \
    cargo build --release --locked --package evalora-server; \
    dx build --web --release --package evalora-web; \
    mkdir /out; \
    cp target/release/evalora-server /out/; \
    cp -r target/dx/evalora-web/release/web/public /out/web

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
ENV BIND_ADDR=0.0.0.0:8080 STATIC_DIR=/app/web STORAGE_DIR=/data
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=5s --start-period=20s CMD ["curl", "-fsS", "http://127.0.0.1:8080/readyz"]
CMD ["/app/evalora-server"]
