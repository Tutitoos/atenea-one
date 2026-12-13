FROM postgres:19@sha256:4ea94de574c17f0372722806c949757050fbb1cd7648410fe45d6bba275cc00e
RUN apt-get update && apt-get install -y --no-install-recommends pgbackrest age python3 && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /var/lib/pgbackrest /var/log/pgbackrest /run/pgbackrest && chown postgres:postgres /var/lib/pgbackrest /var/log/pgbackrest /run/pgbackrest
COPY deploy/backup/pgbackrest.conf /etc/pgbackrest/pgbackrest.conf
COPY deploy/backup/backup-entrypoint.sh /usr/local/bin/backup-entrypoint
COPY deploy/backup/schedule.sh /usr/local/bin/backup-schedule
COPY deploy/backup/verify.sh /usr/local/bin/backup-verify
RUN chmod 755 /usr/local/bin/backup-entrypoint /usr/local/bin/backup-schedule /usr/local/bin/backup-verify
ARG ATENEA_ONE_BUILD_COMMIT=unknown
LABEL org.opencontainers.image.revision=$ATENEA_ONE_BUILD_COMMIT
LABEL org.opencontainers.image.source=https://github.com/Tutitoos/atenea-one
ENTRYPOINT ["backup-entrypoint"]
CMD ["postgres", "-c", "archive_mode=on", "-c", "archive_command=pgbackrest --stanza=atenea archive-push %p", "-c", "archive_timeout=60s"]
