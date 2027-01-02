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

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends python3-venv ca-certificates \
    && python3 -m venv /opt/yfinance \
    && /opt/yfinance/bin/pip install --no-cache-dir yfinance==1.8.0 \
    && rm -rf /var/lib/apt/lists/*
RUN install -d -m 0700 -o 10001 -g 10001 /var/lib/trend-buddy/zerodha
ENV YFINANCE_PYTHON=/opt/yfinance/bin/python \
    ZERODHA_SESSION_FILE=/var/lib/trend-buddy/zerodha/session.json
WORKDIR /app
COPY --from=backend /build/bin/ /usr/local/bin/
COPY --from=frontend /build/dist/ ./public/
USER 10001:10001
EXPOSE 8080
CMD ["trend-buddy"]
