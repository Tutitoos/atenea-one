# Entorno de fuzzing: nightly + cargo-fuzz 0.13.2 sobre el mismo Rust que el repositorio (rust-toolchain.toml,
# con sus componentes rustfmt y clippy). Así `cargo` dentro de /work no necesita red para el toolchain del repo.
FROM rust:1.100.0-bookworm
RUN rustup component add rustfmt clippy \
    && rustup toolchain install nightly --profile minimal \
    && cargo install cargo-fuzz --version 0.13.2 --locked
WORKDIR /work/fuzz
