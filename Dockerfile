# pintu: one static program on an empty image. The same image is the server and the agent.

# Where the program comes from: "build" makes it here. A release says "ready", and uses what it already built, in dist/.
ARG PROGRAM=build

FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev gcc make cmake perl ca-certificates
WORKDIR /src
# "quick" builds in a fraction of the time, for a look around. The program is bigger and a little slower.
ARG PROFILE=release
# How many things to build at once. Fewer need less memory: Docker on a laptop often has little. Empty is one per processor.
ARG JOBS=
# Dependencies first, so that a change in pintu itself builds quickly.
COPY Cargo.toml Cargo.lock ./
COPY crates/core/Cargo.toml crates/core/
COPY crates/client/Cargo.toml crates/client/
RUN mkdir -p src crates/core/src crates/client/src && echo 'fn main(){}' > src/main.rs \
  && touch crates/core/src/lib.rs crates/client/src/lib.rs && cargo build --profile $PROFILE --locked ${JOBS:+--jobs $JOBS}
COPY . .
RUN touch src/main.rs crates/core/src/lib.rs crates/client/src/lib.rs && cargo build --profile $PROFILE --locked ${JOBS:+--jobs $JOBS} && mv target/$PROFILE/pintu /pintu && mkdir /empty

FROM --platform=$BUILDPLATFORM alpine:3 AS ready
RUN apk add --no-cache ca-certificates && mkdir /empty
ARG TARGETARCH
COPY --chmod=755 dist/pintu-linux-$TARGETARCH /pintu

FROM ${PROGRAM} AS program

# Only for demo/docker-compose.yml: a small Linux server to get access to.
FROM python:3-alpine AS demo
# ssh wants to know who it is, also for the user of the seeder.
RUN apk add --no-cache openssh && adduser -D -u 65532 seed && ln -s /demo/codes.py /usr/local/bin/codes && mkdir /shared && chown 65532:65532 /shared
COPY --from=build /pintu /usr/local/bin/pintu

FROM scratch
COPY --from=program /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=program /pintu /usr/local/bin/pintu
COPY --from=program --chown=65532:65532 /empty /data
USER 65532:65532
ENV PATH=/usr/local/bin \
    PINTU_DATA=/data \
    PINTU_LISTEN=0.0.0.0:3010 \
    PINTU_AGENT_CONFIG=/data/agent.toml \
    PINTU_AGENT_STATE=/data/state
VOLUME /data
EXPOSE 3010
ENTRYPOINT ["/usr/local/bin/pintu"]
CMD ["server"]
