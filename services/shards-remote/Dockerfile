# Official immutable manifests. Vercel builds linux/amd64.
FROM tailscale/tailscale:v1.104.4@sha256:ed6480b33c6eb67c9cbd203ed42b9fb57e361986725b6856def71b7a3d9e276c AS tailscale
FROM node:24.24.0-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS build
WORKDIR /app
RUN npm install --global pnpm@12.10.0 --ignore-scripts
COPY package.json pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile --ignore-scripts
COPY tsconfig.json tsconfig.build.json ./
COPY src ./src
RUN pnpm build
RUN rm -rf node_modules && pnpm install --prod --frozen-lockfile --ignore-scripts --offline

# Production dependencies are JavaScript and the Tailscale binaries are statically linked.
FROM node:24.24.0-alpine@sha256:deb5d6677935319519001805859a80efb24b45a7e9e291f574809f3b938eba6f
WORKDIR /app
# The supervisor runs directly with Node. npm and npx are build tools.
RUN rm -rf /usr/local/lib/node_modules/npm /usr/local/bin/npm /usr/local/bin/npx
COPY --from=tailscale /usr/local/bin/tailscale /usr/local/bin/tailscale
COPY --from=tailscale /usr/local/bin/tailscaled /usr/local/bin/tailscaled
COPY --from=tailscale /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build --chown=node:node /app/package.json ./package.json
COPY --from=build --chown=node:node /app/node_modules ./node_modules
COPY --from=build --chown=node:node /app/dist ./dist
ENV NODE_ENV=production TS_EXPERIMENTAL_SERVICE_AUTO_ADVERTISEMENT=false
# Vercel also offers deployment env as build arguments. Declare no secret ARG,
# run no enrollment in the build, and load credentials only at runtime.
USER node
STOPSIGNAL SIGTERM
ENTRYPOINT ["node", "dist/supervisor.js"]
