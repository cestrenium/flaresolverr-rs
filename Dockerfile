FROM lukemathwalker/cargo-chef:latest-rust-1 AS chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS build
COPY --from=planner /app/recipe.json recipe.json
# Install system dependencies needed by btls-sys (BoringSSL)
RUN apt-get update && apt-get install -y cmake libclang-dev clang git
ENV LIBCLANG_PATH=/usr/lib/llvm-14/lib
RUN cargo chef cook --release --recipe-path recipe.json
COPY . .
RUN cargo build --release --bin handler

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*
COPY --from=build /app/target/release/handler /usr/local/bin/handler
ENV PORT=80
EXPOSE 80
ENTRYPOINT ["/usr/local/bin/handler"]
