FROM rust:1.95-bookworm AS build
WORKDIR /src
COPY next/engine/Cargo.toml next/engine/Cargo.lock ./next/engine/
COPY next/engine/crates ./next/engine/crates
COPY native/compose ./native/compose
COPY cleanroom/vectors/A7/observe.rs ./cleanroom/vectors/A7/observe.rs
RUN cargo build --locked --release --manifest-path next/engine/Cargo.toml -p folio-collab-relay

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 folio && useradd --uid 10001 --gid folio --no-create-home folio \
    && install -d -m 0700 -o folio -g folio /var/lib/folio
COPY --from=build /src/next/engine/target/release/collab-relay /usr/local/bin/collab-relay
USER 10001:10001
ENTRYPOINT ["collab-relay"]
CMD ["serve", "/etc/folio/relay.json"]
