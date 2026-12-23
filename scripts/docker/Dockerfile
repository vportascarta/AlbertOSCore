# Outils demandés par Buildroot, rien de plus : il construit le reste lui-même.
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    bc build-essential ca-certificates cpio file git libncurses-dev perl \
    python3 rsync unzip wget which && rm -rf /var/lib/apt/lists/*
ENV LC_ALL=C.UTF-8 HOME=/tmp
