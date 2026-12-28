#!/bin/bash
# Counts server-side protocol work per /api/modules request with Prisma in and out of pgbouncer mode.
for q in "" "?pgbouncer=true"; do
(cd $BRIGHTBOOST/backend && DATABASE_URL="postgresql://postgres@127.0.0.1:5435/brightboost_test$q" DIRECT_URL=postgresql://postgres@127.0.0.1:5435/brightboost_test SESSION_SECRET=baseline-local-only NODE_ENV=production PORT=3490 exec node dist/src/server.js) >/dev/null 2>&1 & n=$!; sleep 2
WHO=student wrk -t1 -c1 -d1s -s get.lua http://127.0.0.1:3490/api/modules > /dev/null
psql postgresql://postgres@localhost:5435/brightboost_test -qAtc 'select pg_stat_statements_reset()' > /dev/null
r=$(WHO=student wrk -t1 -c1 -d1s -s get.lua http://127.0.0.1:3490/api/modules | grep ^RES); echo "mode '$q' $r"
psql postgresql://postgres@localhost:5435/brightboost_test -qAtc "select calls, left(regexp_replace(query,'\s+',' ','g'),90) from pg_stat_statements where query not like '%pg_stat%' order by calls desc limit 6"
kill $n; wait $n 2>/dev/null; done
