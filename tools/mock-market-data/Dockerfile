ARG APP_IMAGE=trend-buddy-e2e:local
FROM ${APP_IMAGE}
ARG KITE_VERSION=0.3.0
USER root
RUN apt-get update && apt-get install -y --no-install-recommends curl libfaketime python3-websockets socat \
    && ln -s /usr/lib/*/faketime/libfaketime.so.1 /usr/local/lib/libfaketime.so.1 \
    && rm -rf /var/lib/apt/lists/*
RUN set -eu; \
    case "$(dpkg --print-architecture)" in amd64) arch=x86_64 ;; arm64) arch=aarch64 ;; *) exit 1 ;; esac; \
    archive="kite-$KITE_VERSION-$arch-unknown-linux-musl.tar.gz"; \
    release="https://github.com/zerodha/kite-cli/releases/download/v$KITE_VERSION"; \
    cd /tmp; \
    curl -fsSLO "$release/$archive"; \
    curl -fsSLO "$release/checksums.txt"; \
    awk -v name="$archive" '$2 == name || $2 == "*" name' checksums.txt | sha256sum -c -; \
    tar -xzf "$archive"; \
    install -m 755 "$(find /tmp -name kite -type f -print -quit)" /usr/local/bin/kite-real; \
    rm "$archive" checksums.txt
COPY kite /usr/local/bin/kite
RUN chmod 755 /usr/local/bin/kite
COPY schedule.py ticker.py /opt/mock-market-data/
USER 10001:10001
