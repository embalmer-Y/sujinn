# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS build
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config \
    && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p sujinn-server -p sujinn-cli -p sujinn-mcp

FROM node:22-bookworm-slim AS web
WORKDIR /web
RUN npm install -g pnpm@11
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web ./
RUN pnpm build

FROM node:22-bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends git ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/sujinnd /usr/local/bin/
COPY --from=build /src/target/release/sujinn /usr/local/bin/
COPY --from=build /src/target/release/sujinn-mcp /usr/local/bin/
COPY --from=web /web/dist /srv/sujinn/web
ENV SUJINN_HOME=/data
ENV SUJINN_WEB_DIST=/srv/sujinn/web
ENV RUST_LOG=info
VOLUME /data
EXPOSE 8787
# 容器内监听 0.0.0.0 需要显式允许明文；请用反向代理做 TLS。
CMD ["sujinnd", "serve", "--bind", "0.0.0.0", "--port", "8787", "--allow-insecure"]
