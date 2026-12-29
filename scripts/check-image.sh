#!/usr/bin/env bash
# check-image.sh IMAGE: starts the image as production does, on an empty Postgres, and looks at it.
set -euo pipefail

image=$1
postgres=postgres:16
# The plan's gate, with the migration check included. The clock starts before Docker does.
ready_ms=1000
name=check-image-$$
base=http://127.0.0.1:3000

cleanup() {
  docker logs "$name" 2>&1 | tail -n 40 || true
  docker rm --force "$name" "$name-db" >/dev/null 2>&1 || true
}
trap cleanup EXIT

fail() {
  echo "check-image: $*" >&2
  exit 1
}

now_ms() { date +%s%3N; }

run() {
  docker run --name "$name" --network host --detach \
    --env DATABASE_URL="postgresql://postgres:postgres@127.0.0.1:5432/postgres" \
    --env DIRECT_URL="postgresql://postgres:postgres@127.0.0.1:5432/postgres" \
    --env SESSION_SECRET="$(openssl rand -hex 32)" --env SERVE_FRONTEND=true "$image" "$@" >/dev/null
}

# Waits until the server can answer, and prints how long that took.
wait_until_ready() {
  local started
  started=$(now_ms)
  until curl --silent --fail --output /dev/null "$base/api/ready"; do
    [ "$(docker inspect --format '{{.State.Running}}' "$name")" = true ] || fail "it stopped"
    [ $(($(now_ms) - started)) -lt 60000 ] || fail "not ready after a minute"
    sleep 0.02
  done
  echo $(($(now_ms) - started))
}

stop() {
  docker stop --time 20 "$name" >/dev/null
  local code
  code=$(docker inspect --format '{{.State.ExitCode}}' "$name")
  [ "$code" = 0 ] || fail "it ended with $code"
  docker rm "$name" >/dev/null
}

docker run --name "$name-db" --network host --detach --env POSTGRES_PASSWORD=postgres "$postgres" >/dev/null
timeout 60 sh -c "until docker exec $name-db pg_isready -h 127.0.0.1 -U postgres; do sleep 0.5; done" >/dev/null

run
echo "an empty database is ready to use after $(wait_until_ready) ms"
stop

run
took=$(wait_until_ready)
echo "a start with nothing to migrate is ready after $took ms"
[ "$took" -lt "$ready_ms" ] || fail "that is more than $ready_ms ms"

curl --silent --fail "$base/health" | grep --quiet '"status":"ok"' || fail "/health"
page=$(curl --silent --fail "$base/")
grep --quiet '<div id="root"' <<<"$page" || fail "the first page is not the client"
script=$(grep --only-matching --max-count=1 '/assets/[^"]*\.js' <<<"$page" | head -n 1)
encoding=$(curl --silent --fail --output /dev/null --header 'Accept-Encoding: br' \
  --write-out '%header{content-encoding}' "$base$script")
[ "$encoding" = br ] || fail "$script came as '$encoding', not br"
refused=$(curl --silent --output /dev/null --write-out '%{http_code}' "$base/api/progress")
[ "$refused" = 401 ] || fail "a stranger got $refused"
stop

run release --check
[ "$(docker wait "$name")" = 0 ] || fail "release --check"
docker rm "$name" >/dev/null

if docker run --name "$name" --rm --network none "$image" >/dev/null 2>&1; then
  fail "it starts without a session secret"
fi
case "$(docker image inspect --format '{{.Config.User}}' "$image")" in
  "" | 0 | root*) fail "it runs as root" ;;
esac
echo "size: $(($(docker image inspect --format '{{.Size}}' "$image") / 1000000)) MB"
