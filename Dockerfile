FROM node:22-bookworm-slim AS frontend
WORKDIR /build
ARG NPM_CONFIG_REGISTRY=https://registry.npmjs.org
COPY frontend/package*.json ./
RUN npm ci --no-audit --no-fund
COPY frontend/ ./
RUN npm run build

FROM rust:1.100.1-bookworm AS backend
WORKDIR /build
COPY backend/ ./
ARG CARGO_BUILD_JOBS=1
ARG CARGO_PROFILE_RELEASE_OPT_LEVEL=0
ARG CARGO_PROFILE_RELEASE_CODEGEN_UNITS=256
RUN --mount=type=cache,id=trend-buddy-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=trend-buddy-cargo-target,target=/build/target,sharing=locked \
    cargo build --locked --release --workspace --bins --message-format=json-render-diagnostics > /tmp/cargo-build.jsonl \
    && mkdir /build/bin \
    && sed -n 's/.*"executable":"\(\/build\/target\/release\/[^"/]*\)".*/\1/p' /tmp/cargo-build.jsonl > /tmp/cargo-executables \
    && while IFS= read -r executable; do cp "$executable" /build/bin/ || exit 1; done < /tmp/cargo-executables \
    && test -x /build/bin/trend-buddy

FROM debian:bookworm-slim AS kite-cli
ARG KITE_VERSION=0.3.0
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl
RUN set -eu; \
    case "$(dpkg --print-architecture)" in amd64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) exit 1 ;; esac; \
    archive="kite-$KITE_VERSION-$arch-unknown-linux-musl.tar.gz"; \
    release="https://github.com/zerodha/kite-cli/releases/download/v$KITE_VERSION"; \
    cd "$(mktemp -d)"; \
    curl -fsSLO "$release/$archive"; \
    curl -fsSLO "$release/checksums.txt"; \
    awk -v name="$archive" '$2 == name || $2 == "*" name' checksums.txt | sha256sum -c -; \
    tar -xzf "$archive"; \
    install -m 755 "$(find . -name kite -type f -print -quit)" /usr/local/bin/kite; \
    kite --version

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3-venv ca-certificates \
    && python3 -m venv /opt/yfinance \
    && /opt/yfinance/bin/pip install --no-cache-dir yfinance==1.8.0 \
    && rm -rf /var/lib/apt/lists/*
ENV YFINANCE_PYTHON=/opt/yfinance/bin/python \
    KITE_CONFIG=/var/lib/trend-buddy/kite/config.json
RUN install -d -o 10001 -g 10001 -m 700 /var/lib/trend-buddy/kite
WORKDIR /app
COPY --from=kite-cli /usr/local/bin/kite /usr/local/bin/kite
COPY --from=backend /build/bin/ /usr/local/bin/
COPY --from=frontend /build/dist/ ./public/
USER 10001:10001
EXPOSE 8080
CMD ["trend-buddy"]
