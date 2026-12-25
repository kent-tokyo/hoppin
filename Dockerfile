# Build the browser assets separately so the release binary embeds the UI.
FROM node:22-bookworm-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
# The guides the AI chat reads are built into the UI.
COPY docs/pipelines.md docs/workflows.md ../docs/
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
RUN apt-get update \
    && apt-get install -y --no-install-recommends libsqlite3-dev libssl-dev pkg-config python3 \
    && rm -rf /var/lib/apt/lists/* \
    && rustup component add llvm-tools
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
COPY scripts/pgo_build.py ./scripts/
COPY --from=web /src/crates/hoppin-server/ui-dist/ ./crates/hoppin-server/ui-dist/
# Profile-guided build: instrumented build, training run, rebuild.
RUN python3 scripts/pgo_build.py build

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libssl3 libsqlite3-0 \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /work \
    && chown 65532:65532 /work
COPY --from=build /src/target/release/hoppin /usr/local/bin/hoppin
ENV HOME=/tmp
WORKDIR /work
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/hoppin"]
CMD ["--help"]
