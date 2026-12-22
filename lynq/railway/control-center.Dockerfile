# Hyperswitch Control Center (dashboard), compiled from GitHub source at a pinned commit.
# Its build runs `git rev-parse HEAD`, so it needs a real clone rather than a source archive.
# To build your own fork: set CONTROL_CENTER_REPO / CONTROL_CENTER_REF on the Railway service.
FROM public.ecr.aws/docker/library/node:24.22.3 AS build
ARG CONTROL_CENTER_REPO=https://github.com/juspay/hyperswitch-control-center.git
ARG CONTROL_CENTER_REF=914fcd14a58304d6ada27d09dfa582bc3e5f5031
ENV NODE_OPTIONS=--max-old-space-size=4096
WORKDIR /src
RUN git init -q . && git remote add origin "$CONTROL_CENTER_REPO" \
    && git fetch -q --depth 1 origin "$CONTROL_CENTER_REF" && git checkout -q FETCH_HEAD
RUN npm ci --no-audit --no-fund && npm run build:prod

FROM public.ecr.aws/docker/library/node:24.22.3-alpine
WORKDIR /usr/src/app
COPY --from=build --chown=node:node /src/dist ./dist
COPY --from=build --chown=node:node /src/package.json ./
USER node
EXPOSE 9000
CMD ["node", "dist/server/server.js"]
