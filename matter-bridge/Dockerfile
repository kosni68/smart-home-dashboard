# syntax=docker/dockerfile:1.7
# Pont Matter : présente les équipements choisis aux assistants vocaux du
# réseau local (Alexa, Google Home, Apple Maison) et relaie leurs commandes au
# tableau de bord. Lancé en réseau hôte (découverte mDNS, IPv6 du réseau local).

FROM node:26-alpine AS build
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY tsconfig.json tsconfig.build.json ./
COPY src ./src
RUN npm run build && npm prune --omit=dev

FROM node:26-alpine
WORKDIR /app
ENV NODE_ENV=production \
    MATTER_STORAGE_PATH=/data \
    MATTER_LOG_LEVEL=notice
COPY --from=build /app/package.json ./
COPY --from=build /app/node_modules ./node_modules
COPY --from=build /app/dist ./dist
# Associations aux assistants et identifiants du pont : à conserver.
RUN mkdir -p /data && chown node:node /data
USER node
VOLUME /data
CMD ["node", "dist/main.js"]
