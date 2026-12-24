# syntax=docker/dockerfile:1
# Builds the app for Windows and Linux without installing anything but Docker.
# build.sh and build.cmd beside this file run it. Or, from the repository:
#   docker build -f packaging/docker/Dockerfile -o dist .

# An old system, so that the Linux program also starts on older ones.
FROM ubuntu:22.04 AS tools
RUN apt-get update \
  && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 \
  && rm -rf /var/lib/apt/lists/*
ENV PATH=/root/.cargo/bin:$PATH
# These older C headers would otherwise assume Windows XP.
ENV CFLAGS_x86_64_pc_windows_gnu=-D_WIN32_WINNT=0x0A00
# For networks that check encrypted connections with a certificate of their own:
#   docker build --secret id=ca,src=company.pem ...
RUN --mount=type=secret,id=ca,target=/etc/ssl/certs/ca-certificates.crt,required=false \
  curl --proto '=https' --tlsv1.2 -sSfo /tmp/rustup-init \
    "https://static.rust-lang.org/rustup/dist/$(uname -m)-unknown-linux-gnu/rustup-init" \
  && chmod +x /tmp/rustup-init \
  && /tmp/rustup-init -y --profile minimal --default-toolchain none \
  && rm /tmp/rustup-init
WORKDIR /src
COPY rust-toolchain.toml .
# The version in rust-toolchain.toml.
RUN --mount=type=secret,id=ca,target=/etc/ssl/certs/ca-certificates.crt,required=false \
  rustup toolchain install && rustup target add x86_64-pc-windows-gnu

FROM tools AS build
COPY . .
# The caches stay between builds, so that only what changed is compiled again.
# Cargo uses all processors that Docker is given.
RUN --mount=type=secret,id=ca,target=/etc/ssl/certs/ca-certificates.crt,required=false \
  --mount=type=cache,target=/root/.cargo/registry \
  --mount=type=cache,target=/src/target \
  cargo build --release --locked -p memories-app --target x86_64-pc-windows-gnu \
  && cargo build --release --locked -p memories-app \
  && mkdir -p /out/windows /out/linux \
  && cp target/x86_64-pc-windows-gnu/release/memories.exe LICENSE /out/windows/ \
  && cp target/release/memories LICENSE /out/linux/

# Only this ends up in the output folder.
FROM scratch
COPY --from=build /out /
