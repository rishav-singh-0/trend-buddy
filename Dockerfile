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
RUN cargo build --locked --release --workspace --bins
RUN mkdir /build/bin && find /build/target/release -maxdepth 1 -type f -perm -u=x -exec cp {} /build/bin/ \;

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=backend /build/bin/ /usr/local/bin/
COPY --from=frontend /build/dist/ ./public/
USER 10001:10001
EXPOSE 8080
CMD ["trend-buddy"]
