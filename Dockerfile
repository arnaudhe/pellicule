# Pellicule from source: `docker build -t pellicule .`
# (Release images are built from the release binaries: .github/Dockerfile.release.)
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN cargo build --release --locked && cp target/release/pellicule /pellicule

# ffmpeg is needed at runtime (avi/wmv/mkv conversion, video thumbnails,
# embedded subtitles), hence Alpine rather than a distroless base.
FROM alpine:3
RUN apk add --no-cache ffmpeg \
 && adduser -D -H -u 10001 pellicule \
 && mkdir -p /cache && chown pellicule /cache
COPY --from=build /pellicule /usr/local/bin/pellicule
USER pellicule
ENV PELLICULE_ROOT=/media PELLICULE_IP=0.0.0.0 PELLICULE_PORT=8080 PELLICULE_CACHE=/cache
EXPOSE 8080
VOLUME /cache
ENTRYPOINT ["/usr/local/bin/pellicule"]
