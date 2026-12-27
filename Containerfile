# Development image for NetSweep: Rust toolchain + coverage and mutation tooling.
# Nothing is installed on the host; everything runs through ./dev.
FROM docker.io/library/rust:1-bookworm

RUN rustup component add llvm-tools-preview clippy rustfmt \
 && cargo install cargo-llvm-cov cargo-mutants --locked \
 && rm -rf /usr/local/cargo/registry

# `ip`, which netsweep itself needs (./dev run).
RUN apt-get update \
 && apt-get install -y --no-install-recommends iproute2 \
 && rm -rf /var/lib/apt/lists/*

WORKDIR /app
