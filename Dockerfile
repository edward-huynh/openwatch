# The collector only. Build context is this folder (ops/).
FROM rust:1.93-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p ops-collector && cp target/release/ops-collector /ops-collector

FROM alpine:3.24
RUN adduser -D -H -u 10001 ops && mkdir /data && chown ops /data
COPY --from=build /ops-collector /usr/local/bin/ops-collector
USER ops
EXPOSE 9200
CMD ["ops-collector"]
