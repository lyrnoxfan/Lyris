FROM debian:13-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
ARG LYRIS_BINARY=target/release/lyris
COPY --chmod=0555 ${LYRIS_BINARY} /usr/local/bin/lyris
WORKDIR /etc/lyris
USER 65532:65532
EXPOSE 4433/tcp 4433/udp
ENTRYPOINT ["/usr/local/bin/lyris"]
CMD ["server", "server.json"]
