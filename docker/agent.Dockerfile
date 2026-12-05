# syntax=docker/dockerfile:1.7
ARG NODE_VERSION=22
ARG DEBIAN=bookworm

FROM node:${NODE_VERSION}-${DEBIAN}-slim
ARG CLAUDE_CODE_VERSION=latest
ARG CODEX_VERSION=latest
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git less procps ripgrep \
    && rm -rf /var/lib/apt/lists/*
RUN npm install -g "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" "@openai/codex@${CODEX_VERSION}" \
    && npm cache clean --force
ENV GIT_CONFIG_NOSYSTEM=1 \
    DISABLE_AUTOUPDATER=1
