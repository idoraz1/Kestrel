# ghcr.io/idoraz1/kestrel-server. The release workflow puts the program in dist/linux/<arch>/ first.
FROM --platform=$BUILDPLATFORM debian:bookworm-slim AS certs
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates

FROM debian:bookworm-slim
LABEL org.opencontainers.image.source="https://github.com/idoraz1/Kestrel" \
      org.opencontainers.image.description="Kestrel server: WhatsApp flows, an agent API and a web page that stay on while your PC is off" \
      org.opencontainers.image.licenses="GPL-3.0-only"
ARG TARGETARCH
COPY --from=certs /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --chmod=755 server/start.sh /start.sh
COPY LICENSE /usr/share/doc/kestrel/LICENSE
COPY dist/linux/${TARGETARCH}/THIRD-PARTY-NOTICES.txt /usr/share/doc/kestrel/
COPY --chmod=755 dist/linux/${TARGETARCH}/kestrel /usr/local/bin/kestrel
ENV KESTREL_DATA=/data HOME=/data
VOLUME /data
EXPOSE 7777
ENTRYPOINT ["/start.sh"]
