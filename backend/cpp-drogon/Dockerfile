FROM ubuntu:24.04 AS builder
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends build-essential cmake libdrogon-dev ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY backend/cpp-drogon ./backend/cpp-drogon
RUN cmake -S backend/cpp-drogon -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build --config Release -j2

FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends libdrogon ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/build/qoin-gateway /usr/local/bin/qoin-gateway
ENV PORT=10000
EXPOSE 10000
CMD ["qoin-gateway"]
