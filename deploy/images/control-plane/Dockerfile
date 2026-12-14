FROM rust:1.99@sha256:931c2c0531a8b143e044f0f3914dfe802f15bb3d1955f0b657e9359327ac2ffc AS build
ARG ATENEA_ONE_BUILD_COMMIT=unknown
ENV ATENEA_ONE_BUILD_COMMIT=$ATENEA_ONE_BUILD_COMMIT
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps/agent ./apps/agent
COPY apps/control-plane ./apps/control-plane
COPY apps/coordinator ./apps/coordinator
COPY apps/relay ./apps/relay
COPY apps/cli ./apps/cli
RUN --mount=type=cache,id=atenea-one-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=atenea-one-cargo-target,target=/app/target,sharing=locked \
    cargo build --release --locked -p atenea-one-control-plane -p atenea-one-coordinator -p atenea-one-relay -p atenea-one-cli \
    && mkdir /out \
    && cp target/release/atenea-one-control-plane target/release/atenea-one-coordinator target/release/atenea-one-relay target/release/atenea-one /out/
COPY deploy/images/healthcheck.rs /healthcheck.rs
RUN rustc --edition=2024 -O /healthcheck.rs -o /out/healthcheck \
    && rustc --edition=2024 --test /healthcheck.rs -o /healthcheck-test \
    && /healthcheck-test

FROM node:24-bookworm-slim@sha256:55fb5f5a527ea2c5c4a95f963e48ef90aa38c7b346054fdc8ee9957a2b55d205 AS web
WORKDIR /app
COPY scripts/install-pnpm.sh ./scripts/install-pnpm.sh
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN sh scripts/install-pnpm.sh
COPY apps/web/package.json ./apps/web/package.json
COPY packages/api-client ./packages/api-client
COPY packages/ui-tokens ./packages/ui-tokens
COPY docs/api/openapi.json ./docs/api/openapi.json
RUN --mount=type=cache,id=atenea-one-pnpm-store,target=/pnpm/store,sharing=locked \
    pnpm install --frozen-lockfile --store-dir /pnpm/store
COPY apps/web/app ./apps/web/app
COPY apps/web/scripts ./apps/web/scripts
COPY apps/web/vite.config.ts apps/web/react-router.config.ts apps/web/tsconfig.json ./apps/web/
RUN pnpm --filter @atenea-one/web build

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:3ee00291cf386ec52a552e6a858d555debd74776eb4bfa53fa3df2cd6677515e AS tools
ARG ATENEA_ONE_BUILD_COMMIT=unknown
LABEL org.opencontainers.image.revision=$ATENEA_ONE_BUILD_COMMIT
COPY --from=build /out/atenea-one /usr/local/bin/atenea-one
COPY --from=build /out/atenea-one-coordinator /usr/local/bin/atenea-one-coordinator
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/atenea-one"]

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:3ee00291cf386ec52a552e6a858d555debd74776eb4bfa53fa3df2cd6677515e AS runtime
ARG ATENEA_ONE_BUILD_COMMIT=unknown
LABEL org.opencontainers.image.revision=$ATENEA_ONE_BUILD_COMMIT
LABEL org.opencontainers.image.source=https://github.com/Tutitoos/atenea-one
COPY --from=build /out/atenea-one-control-plane /usr/local/bin/atenea-one-control-plane
COPY --from=build /out/atenea-one /usr/local/bin/atenea-one
COPY --from=build /out/healthcheck /usr/local/bin/healthcheck
COPY --from=web /app/apps/web/build/client /usr/share/atenea-one/web
ENV ATENEA_ONE_CP_WEB_DIR=/usr/share/atenea-one/web ATENEA_ONE_CP_LISTEN=0.0.0.0:8080
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/atenea-one-control-plane"]
