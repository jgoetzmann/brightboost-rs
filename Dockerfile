# The one image: the server, and the client it serves. DEPLOYMENT.md lists its variables.

FROM node:20-alpine AS client
WORKDIR /app
COPY . .
RUN npm ci
# Vite writes these into the client while it builds, so they must be here and not only where the
# image runs. Railway passes each ARG from the service variable of the same name.
#   VITE_API_BASE       where the API is: /api, on the same origin
#   VITE_DONATION_URL   the checkout to offer while the API does not answer
#   VITE_POSTHOG_KEY    without it, no analytics; VITE_POSTHOG_HOST must be of the same region
#   VITE_K2_READ_ALOUD  only for a classroom pilot (docs/accessibility/k2-read-aloud.md)
ARG VITE_API_BASE=/api
ARG VITE_DONATION_URL
ARG VITE_POSTHOG_KEY
ARG VITE_POSTHOG_HOST
ARG VITE_K2_READ_ALOUD=false
RUN export VITE_API_BASE VITE_DONATION_URL VITE_POSTHOG_KEY VITE_POSTHOG_HOST VITE_K2_READ_ALOUD \
  && npm run build

FROM rust:1.100.1-slim-bookworm AS server
# aws-lc-sys and mimalloc compile C.
RUN apt-get update && apt-get install --yes --no-install-recommends cmake make g++ \
  && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY .sqlx .sqlx
COPY crates crates
COPY migrations migrations
COPY seed seed
RUN SQLX_OFFLINE=true cargo build --release --locked --package brightboost-server
COPY --from=client /app/dist dist
RUN target/release/brightboost-server pack

FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /app
COPY --from=server /app/target/release/brightboost-server /usr/local/bin/
COPY --from=server /app/dist dist
ENV NODE_ENV=production
EXPOSE 3000
# Brings the database up to date, or stops without having changed it, and then serves.
ENTRYPOINT ["brightboost-server"]
CMD ["release"]
