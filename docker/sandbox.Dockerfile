# syntax=docker/dockerfile:1.7
ARG NODE_VERSION=22
ARG RUST_VERSION=1.99.1
ARG DEBIAN=bookworm

FROM rust:${RUST_VERSION}-${DEBIAN} AS core
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY vendor vendor
COPY apps/desktop/src-tauri apps/desktop/src-tauri
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p berth \
    && install -m 0755 target/release/berth /usr/local/bin/

FROM node:${NODE_VERSION}-${DEBIAN}-slim
ARG CLAUDE_CODE_VERSION=latest
ARG REPOS=""
ARG SETUP=""
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git gnupg openssh-client procps tini \
    && install -d -m 0755 /etc/apt/keyrings \
    && curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg -o /etc/apt/keyrings/githubcli.gpg \
    && echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/githubcli.gpg] https://cli.github.com/packages stable main" > /etc/apt/sources.list.d/github-cli.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends gh \
    && rm -rf /var/lib/apt/lists/*
RUN npm install -g "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" && npm cache clean --force
COPY --from=core /usr/local/bin/berth /usr/local/bin/berth
COPY docker/sandbox-entrypoint.sh /usr/local/bin/berth-sandbox-entrypoint
RUN chmod 0755 /usr/local/bin/berth-sandbox-entrypoint
USER node
ENV BERTH_DATA_DIR=/home/node/.berth-data \
    BERTH_RUNTIME_DIR=/home/node/.berth-run \
    HOME=/home/node
WORKDIR /home/node/repos
RUN --mount=type=secret,id=git_token,uid=1000 \
    set -eu; \
    mkdir -p "$BERTH_DATA_DIR" "$BERTH_RUNTIME_DIR"; \
    for repo in $REPOS; do \
      dir="$(basename "$repo" .git)"; \
      if [ -f /run/secrets/git_token ]; then \
        git -c credential.helper='!f() { echo username=x-access-token; echo "password=$(cat /run/secrets/git_token)"; }; f' clone --quiet "$repo" "$dir"; \
      else \
        git clone --quiet "$repo" "$dir"; \
      fi; \
      berth add "$dir"; \
    done; \
    if [ -n "$SETUP" ]; then sh -c "$SETUP"; fi; \
    berth kill || true; \
    rm -f "$BERTH_RUNTIME_DIR"/*
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/berth-sandbox-entrypoint"]
