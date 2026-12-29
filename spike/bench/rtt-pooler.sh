#!/bin/bash
# rtt-pooler.sh <rtt_us> <base_port>: as rtt.sh, but in the transaction-pooler mode production uses (no named prepared statements)
us=$1 b=$2; ../target/release/delay-proxy 127.0.0.1:$b 127.0.0.1:5435 $us & px=$!; sleep 0.3
export SESSION_SECRET=baseline-local-only DATABASE_URL=postgresql://postgres@127.0.0.1:$b/brightboost_test; export DIRECT_URL=$DATABASE_URL
(cd $BRIGHTBOOST/backend && DATABASE_URL="$DATABASE_URL?pgbouncer=true" NODE_ENV=production PORT=$((b+1)) exec node dist/src/server.js) >/dev/null 2>&1 & n=$!
DATABASE_URL="$DATABASE_URL?statement-cache-capacity=0" VARIANT=straight PORT=$((b+2)) ../target/release/slice-server & s=$!; DATABASE_URL="$DATABASE_URL?statement-cache-capacity=0" VARIANT=folded PORT=$((b+3)) ../target/release/slice-server & f=$!; sleep 2.5
pgbench -h 127.0.0.1 -p $b -U postgres brightboost_test -n -M prepared -c1 -T1 -f floor/ready.sql 2>/dev/null | awk -v u=$us '/latency average/{print "rtt_us=" u " pgbench SELECT 1 ms=" $4}'
i=0; for x in node straight folded; do i=$((i+1)); p=$((b+i)); for e in "student /api/modules" "student /api/avatar/specialty-status" "teacher /api/teacher/courses" "learner /api/pathways/student/home"; do set -- $e
 WHO=$1 wrk -t1 -c1 -d1s -s get.lua http://127.0.0.1:$p$2 > /dev/null; echo "rtt_us=$us $x $2 $(WHO=$1 wrk -t1 -c1 -d1s -s get.lua http://127.0.0.1:$p$2 | grep ^RES)"; done
 run=r$us$x$RANDOM; node mkwrite.mjs $run 100; echo "rtt_us=$us $x complete-activity $(RUN=$run TH=1 wrk -t1 -c1 -d2s -s post.lua http://127.0.0.1:$p | grep ^RES)"; done
kill $n $s $f $px
