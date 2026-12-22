# Hyperswitch Web SDK (HyperLoader.js + card iframe), compiled from GitHub source at a pinned commit
# and served as static files. The backend and SDK origins are compiled in, including into the CSP.
FROM public.ecr.aws/docker/library/node:24.22.3 AS build
ARG WEB_SDK_REPO=https://github.com/juspay/hyperswitch-web.git
ARG WEB_SDK_REF=3d460b3ea7db6b1a0fbdf28b60b6870ce4ba15aa
# Public https origins, no trailing slash: the router and this service itself.
ARG ENV_BACKEND_URL
ARG ENV_SDK_URL
RUN test -n "$ENV_BACKEND_URL" && test -n "$ENV_SDK_URL"
WORKDIR /src
RUN git init -q . && git remote add origin "$WEB_SDK_REPO" \
    && git fetch -q --depth 1 origin "$WEB_SDK_REF" && git checkout -q FETCH_HEAD \
    && git submodule update --init --recursive --depth 1
# SDK_TAG_VERSION fixes the public path to /web/lynq/v1/HyperLoader.js across SDK upgrades.
ENV SDK_TAG_VERSION=lynq ENV_BACKEND_URL=$ENV_BACKEND_URL ENV_SDK_URL=$ENV_SDK_URL
RUN npm ci --ignore-scripts --no-audit --no-fund && npm run re:build && npm run build:sandbox \
    && rm -f dist/sandbox/v1/bundle-report.html

FROM public.ecr.aws/docker/library/nginx:alpine
COPY --from=build /src/dist/sandbox /usr/share/nginx/html/web/lynq
COPY lynq/railway/web-sdk.nginx.conf /etc/nginx/conf.d/default.conf
EXPOSE 9050
