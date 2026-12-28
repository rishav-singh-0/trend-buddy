ARG APP_IMAGE=trend-buddy-e2e:local
FROM ${APP_IMAGE}
USER root
RUN apt-get update && apt-get install -y --no-install-recommends libfaketime \
    && ln -s /usr/lib/*/faketime/libfaketime.so.1 /usr/local/lib/libfaketime.so.1 \
    && rm -rf /var/lib/apt/lists/*
COPY kite /usr/local/bin/kite
RUN chmod 755 /usr/local/bin/kite
COPY schedule.py /usr/local/bin/schedule.py
USER 10001:10001
