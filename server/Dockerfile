# syntax=docker/dockerfile:1

FROM golang:1.24-alpine AS builder
WORKDIR /src

ARG GOPROXY=https://proxy.golang.org,direct
ENV GOPROXY=${GOPROXY}

COPY go.mod go.sum ./
RUN go mod download || (GOPROXY=https://goproxy.cn,direct go mod download)

COPY . .
RUN CGO_ENABLED=0 GOOS=linux go build -trimpath -ldflags="-s -w" -o /out/signal ./cmd/signal && \
    CGO_ENABLED=0 GOOS=linux go build -trimpath -ldflags="-s -w" -o /out/relay ./cmd/relay

FROM alpine:3.21 AS signal
LABEL org.opencontainers.image.source="https://github.com/luoqingciya/NovaDesk"
LABEL org.opencontainers.image.licenses="AGPL-3.0-only"
RUN adduser -D -H -u 10001 novadesk
USER novadesk
WORKDIR /app
COPY --from=builder /out/signal /usr/local/bin/signal
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/signal"]

FROM alpine:3.21 AS relay
LABEL org.opencontainers.image.source="https://github.com/luoqingciya/NovaDesk"
LABEL org.opencontainers.image.licenses="AGPL-3.0-only"
RUN adduser -D -H -u 10001 novadesk
USER novadesk
WORKDIR /app
COPY --from=builder /out/relay /usr/local/bin/relay
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/relay"]
