FROM rust:1.87.0-alpine AS base

WORKDIR /usr/src/app

RUN set -eux; \
    apk add --no-cache musl-dev pkgconfig openssl-dev openssl-libs-static; \
    rm -rf $CARGO_HOME/registry

COPY Cargo.toml Cargo.lock ./
COPY crates/admin/Cargo.toml crates/admin/Cargo.toml

# The other workspace members only need to exist for the workspace to resolve
RUN for crate in ssg backend; do \
        mkdir -p crates/$crate/src && \
        printf '[package]\nname = "blog-%s-stub"\nversion = "0.1.0"\nedition = "2021"\n' "$crate" > crates/$crate/Cargo.toml && \
        echo 'fn main() {}' > crates/$crate/src/main.rs; \
    done && \
    mkdir -p crates/admin/src crates/admin/assets && \
    echo 'fn main() {}' > crates/admin/src/main.rs

# Build dependencies (cache layer)
RUN cargo build -p blog-admin --release && \
    rm -f target/release/blog-admin* && \
    rm -f target/release/deps/blog_admin* && \
    rm -rf target/release/.fingerprint/blog-admin* && \
    rm -rf crates/admin/src

FROM base AS builder

COPY crates/admin/src crates/admin/src
COPY crates/admin/assets crates/admin/assets
RUN cargo build -p blog-admin --release

FROM alpine:3.20.2

COPY --from=builder /usr/src/app/target/release/blog-admin /usr/local/bin/blog-admin

USER nobody
EXPOSE 8080

CMD ["blog-admin"]
