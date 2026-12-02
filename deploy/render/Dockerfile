# syntax=docker/dockerfile:1

FROM rust:1.100.0-bookworm AS build

WORKDIR /src

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates clang cmake libclang-dev nodejs npm \
    && rm -rf /var/lib/apt/lists/*

RUN rustup target add wasm32-unknown-unknown

RUN --mount=type=cache,id=jbotci-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=jbotci-cargo-git,target=/usr/local/cargo/git/db,sharing=locked \
    --mount=type=cache,id=jbotci-cargo-install-target,target=/tmp/cargo-install-target,sharing=locked \
    CARGO_TARGET_DIR=/tmp/cargo-install-target \
    cargo install dioxus-cli --version 0.7.10 --locked

COPY . .

ARG BASE_PATH=/
ARG WEB_EMBEDDINGS_BASE_URL=https://assets.jbotci.app/embeddings/web/v1
ARG SERVER_EMBEDDING_MODEL_KEY=f2llm-v2-80m-q4-k-m-320
ARG RENDER_GIT_COMMIT=
ARG JBOTCI_GIT_COMMIT=

RUN --mount=type=cache,id=jbotci-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=jbotci-cargo-git,target=/usr/local/cargo/git/db,sharing=locked \
    --mount=type=cache,id=jbotci-cargo-target,target=/src/target,sharing=locked \
    set -eux; \
    build_commit="${JBOTCI_GIT_COMMIT:-${RENDER_GIT_COMMIT:-}}"; \
    if ! printf '%s' "${build_commit}" | grep -Eq '^[0-9a-fA-F]{40}$'; then \
        echo >&2 "expected RENDER_GIT_COMMIT or JBOTCI_GIT_COMMIT build arg to be a 40-character hexadecimal Git commit hash"; \
        exit 1; \
    fi; \
    export JBOTCI_GIT_COMMIT="${build_commit}"; \
    export JBOTCI_WEB_EMBEDDINGS_BASE_URL="${WEB_EMBEDDINGS_BASE_URL}"; \
    cargo run --release -p xtask -- dist-server \
        --out-dir /opt/jbotci \
        --base-path "${BASE_PATH}" \
        --skip-web-embeddings; \
    export JBOTCI_SERVER_EMBEDDING_MODEL_KEY="${SERVER_EMBEDDING_MODEL_KEY}"; \
    export JBOTCI_EMBEDDING_MODEL_DIR=/opt/jbotci/embeddings/models; \
    export JBOTCI_EMBEDDING_INDEX_DIR=/opt/jbotci/embeddings/indexes; \
    /opt/jbotci/server setup \
        --embedding \
        --model "${JBOTCI_SERVER_EMBEDDING_MODEL_KEY}" \
        --use-precomputed always \
        --skip-validation

FROM debian:bookworm-slim AS runtime

ARG SERVER_EMBEDDING_MODEL_KEY=f2llm-v2-80m-q4-k-m-320

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libstdc++6 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /opt/jbotci --shell /usr/sbin/nologin jbotci

WORKDIR /opt/jbotci

COPY --from=build /opt/jbotci/server ./server
COPY --from=build /opt/jbotci/public ./public
COPY --from=build --chown=jbotci:jbotci /opt/jbotci/embeddings ./embeddings

# One arena per allocating thread is more than this instance can afford: with
# the embedding model resident, the same measured run peaks at 591 MiB instead
# of 429 (docs/discord-app.md). The service has 512 MiB, so the assumption
# travels with the image rather than with a dashboard setting.
ENV MALLOC_ARENA_MAX=2
ENV IP=0.0.0.0
ENV PORT=10000
ENV DIOXUS_ASSET_ROOT=/
ENV DIOXUS_PUBLIC_PATH=/opt/jbotci/public
ENV JBOTCI_WEB_EMBEDDINGS_BASE_URL=https://assets.jbotci.app/embeddings/web/v1
ENV JBOTCI_SERVER_EMBEDDING_MODEL_KEY=${SERVER_EMBEDDING_MODEL_KEY}
ENV JBOTCI_EMBEDDING_MODEL_DIR=/opt/jbotci/embeddings/models
ENV JBOTCI_EMBEDDING_INDEX_DIR=/opt/jbotci/embeddings/indexes

EXPOSE 10000

USER jbotci

CMD ["./server"]
