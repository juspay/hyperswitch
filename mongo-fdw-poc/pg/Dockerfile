# Postgres 18 with the packaged mongo_fdw extension from the PostgreSQL apt repository.
FROM postgres:18
RUN apt-get update \
 && apt-get install -y --no-install-recommends postgresql-18-mongo-fdw \
 && rm -rf /var/lib/apt/lists/*
