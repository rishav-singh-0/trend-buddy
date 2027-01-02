ARG APP_IMAGE=trend-buddy-e2e:local
FROM ${APP_IMAGE}
USER root
RUN apt-get update && apt-get install -y --no-install-recommends curl libfaketime python3-websockets socat \
    && ln -s /usr/lib/*/faketime/libfaketime.so.1 /usr/local/lib/libfaketime.so.1 \
    && rm -rf /var/lib/apt/lists/*
COPY schedule.py ticker.py kite_api.py /opt/mock-market-data/
USER 10001:10001
