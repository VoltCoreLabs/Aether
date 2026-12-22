# amd64 child digest for Docker Official Image ubuntu:24.04, verified 2026-12-22.
FROM ubuntu:24.04@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    python3 xvfb xauth fonts-dejavu-core libdbus-1-3 libfontconfig1 libfreetype6 \
    libglib2.0-0t64 libharfbuzz0b liblzma5 libudev1 libunwind8 libgl1-mesa-dri \
    libgl1 libegl1 libegl-mesa0 libgles2 libvulkan1 libwayland-client0 libx11-xcb1 \
    libxcb-randr0 libxcb-render0 libxcb-shape0 libxcb-xfixes0 libxkbcommon0 \
    libxkbcommon-x11-0 libxmu6 libasound2t64 && rm -rf /var/lib/apt/lists/*
COPY --chmod=0555 contained_https /fixture/contained_https
COPY --chmod=0444 inner.py /fixture/inner.py
RUN mkdir /fixture/channel && touch /fixture/channel/relay.sock /fixture/ca.pem \
    && chmod 0555 /fixture/channel && chmod 0444 /fixture/channel/relay.sock /fixture/ca.pem \
    && ldd /fixture/contained_https >/tmp/libs \
    && ! grep -F 'not found' /tmp/libs && rm /tmp/libs
USER 65534:65534
ENTRYPOINT ["/usr/bin/env","-i","HOME=/tmp/owned-home","PATH=/usr/bin:/bin","/usr/bin/python3","-I","-B","/fixture/inner.py"]
