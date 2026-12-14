# chun-7ml
# Image that builds a fully static chun for Linux (any distro): Alpine, so
# Rust targets musl and links statically, with Chez 10.4.1 built from the
# upstream release against musl (no curses, see DECISIONS.md D3).
FROM docker.io/library/alpine:3.22
RUN apk add --no-cache build-base curl bash rustup sqlite-dev sqlite-static >/dev/null
RUN mkdir -p /usr/src && curl -fsSL https://github.com/cisco/ChezScheme/releases/download/v10.4.1/csv10.4.1.tar.gz | tar xz -C /usr/src \
 && cd /usr/src/csv10.4.1 && ./configure --disable-x11 --disable-curses --installprefix=/opt/chez >/dev/null \
 && make -j"$(nproc)" >/dev/null 2>&1 && make install >/dev/null && rm -rf /usr/src/csv10.4.1
# Alpine's packaged Rust lags crates' minimum versions; rustup's stable
# toolchain on a musl host targets musl and links statically.
RUN rustup-init -y -q --profile minimal --default-toolchain stable
ENV PATH=/root/.cargo/bin:/opt/chez/bin:$PATH \
    CHUN_CHEZ=/opt/chez/bin/scheme
RUN apk add --no-cache libuv-dev libuv-static >/dev/null
RUN apk add --no-cache openssl-dev openssl-libs-static >/dev/null
RUN apk add --no-cache git openssh-keygen >/dev/null
