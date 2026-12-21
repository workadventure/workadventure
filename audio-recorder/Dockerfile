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
EXPOSE 9090
WORKDIR /usr/src
RUN apt-get update && apt-get install -y git curl && rm -rf /var/lib/apt/lists/*
COPY package.json package-lock.json ./
COPY audio-recorder/package.json audio-recorder/package.json
COPY libs/messages/package.json libs/messages/package.json
COPY libs/audio-capture-shared/package.json libs/audio-capture-shared/package.json
ENV NODE_ENV=production
RUN npm ci --omit=dev --workspace audio-recorder
COPY libs/messages ./libs/messages
COPY libs/audio-capture-shared ./libs/audio-capture-shared
COPY --from=proto-builder /usr/libs/messages/src ./libs/messages/src
COPY audio-recorder ./audio-recorder
WORKDIR /usr/src/audio-recorder
HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=6 CMD curl -fs http://localhost:9090/healthz || exit 1
USER node
CMD ["npm", "run", "runprod"]
