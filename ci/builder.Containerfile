# chun-il6
# Image that builds chun for Linux: pinned Chez 10.4.1 from the upstream
# release (no curses, see DECISIONS.md D3) + a Rust toolchain.
FROM docker.io/library/debian:trixie-slim
RUN apt-get update -qq && apt-get install -y -qq build-essential curl ca-certificates >/dev/null
RUN curl -fsSL https://github.com/cisco/ChezScheme/releases/download/v10.4.1/csv10.4.1.tar.gz | tar xz -C /usr/src \
 && cd /usr/src/csv10.4.1 && ./configure --disable-x11 --disable-curses --installprefix=/opt/chez >/dev/null \
 && make -j"$(nproc)" >/dev/null 2>&1 && make install >/dev/null && rm -rf /usr/src/csv10.4.1
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal
ENV PATH=/root/.cargo/bin:/opt/chez/bin:$PATH \
    CHUN_CHEZ=/opt/chez/bin/scheme
