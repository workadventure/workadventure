# Build context: the repository root.
# protobuf build
FROM --platform=$BUILDPLATFORM node:24-trixie-slim AS proto-builder
WORKDIR /usr/src
COPY messages/package-lock.json messages/package.json ./
RUN npm ci
COPY messages .
COPY libs ./../libs
RUN npm run tag-version && npm run ts-proto

# final production image (glibc: uWebSockets.js ships no musl build)
FROM node:24-trixie-slim
EXPOSE 8080 9090
WORKDIR /usr/src
RUN apt-get update && apt-get install -y git && rm -rf /var/lib/apt/lists/*
COPY package.json package-lock.json ./
COPY audio-gateway/package.json audio-gateway/package.json
COPY libs/messages/package.json libs/messages/package.json
COPY libs/audio-capture-shared/package.json libs/audio-capture-shared/package.json
ENV NODE_ENV=production
RUN npm ci --omit=dev --workspace audio-gateway
COPY libs/messages ./libs/messages
COPY libs/audio-capture-shared ./libs/audio-capture-shared
COPY --from=proto-builder /usr/libs/messages/src ./libs/messages/src
COPY audio-gateway ./audio-gateway
WORKDIR /usr/src/audio-gateway
HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=6 CMD node -e "fetch('http://localhost:9090/healthz').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))"
USER node
CMD ["npm", "run", "runprod"]
