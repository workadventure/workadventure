# syntax=docker/dockerfile:1.7
#
# Build context: server-rust/.
#
# dev: the socle's "server" variant (dev/stack.yaml) bind-mounts the repo at /usr/src/app and runs
#   SERVER_COMMAND from dev.env (cargo watch). Build caches live in the /cache volume.
# prod: a release image. From server-rust/, build the map UI first:
#   docker buildx build -f ../map-storage/Dockerfile --target ui-export --output type=local,dest=target/map-ui ..
#   docker build --build-context protos=../messages/protos --build-context pusherdata=../play/src/pusher/data \
#     --build-context mapui=target/map-ui --target prod -t wa-server-rust .

FROM rust:1.94.1-bookworm AS base
# CARGO_BUILD_JOBS caps the memory of a build: the Docker VM is shared with the other stacks.
ENV CARGO_TERM_COLOR=always \
    CARGO_BUILD_JOBS=4

FROM base AS dev
RUN cargo install cargo-watch --locked --version 8.5.3
# Outside the bind mount, which is slow on macOS, and kept across restarts.
ENV CARGO_TARGET_DIR=/cache/target \
    CARGO_HOME=/cache/cargo

FROM base AS build
WORKDIR /usr/src/workadventure/server-rust
COPY --from=protos . /usr/src/workadventure/messages/protos
COPY --from=pusherdata . /usr/src/workadventure/play/src/pusher/data
COPY . .
ARG VERSION=dev
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/src/workadventure/server-rust/target \
    WA_RELEASE_VERSION="$VERSION" cargo build --release --locked --bin workadventure-server \
    && cp target/release/workadventure-server /usr/local/bin/

FROM debian:bookworm-slim AS prod
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/workadventure-server /usr/local/bin/
WORKDIR /usr/src/workadventure
COPY --from=mapui / ./dist-ui/
# As the map-storage image: the maps in /maps, owned by uid 1000 (the chart chowns its volume to 1000:1000).
ENV STORAGE_DIRECTORY=/maps
RUN useradd --uid 1000 --create-home wa && mkdir /maps && chown wa:wa /maps
USER 1000
EXPOSE 3000
CMD ["workadventure-server"]
