#!/bin/bash
# wload.sh <name> <port> <pid> <conns> <secs> <students>
run=$1$4$RANDOM; node mkwrite.mjs $run $6; th=1; [ "$4" -gt 1 ] && th=2
a=$(awk '{print $14+$15}' /proc/$3/stat); r=$(RUN=$run TH=$th wrk -t$th -c$4 -d${5}s -s post.lua http://127.0.0.1:$2 | grep ^RES); b=$(awk '{print $14+$15}' /proc/$3/stat); n=${r##*n=}
rows=$(psql postgresql://postgres@localhost:5435/brightboost_test -qAtc "select count(*)||' completions, '||(select count(*) from \"Avatar\" a where a.\"studentId\" like 'load-$run-%' and a.xp <> 50*(select count(*) from \"Progress\" p where p.\"studentId\"=a.\"studentId\") + 100*(a.level-1))||' wrong ledgers' from \"Progress\" where \"studentId\" like 'load-$run-%'")
echo "$1 c=$4 complete-activity $r cpu_ms=$(awk -v d=$((b-a)) -v n=$n 'BEGIN{printf "%.4f", d*10/n}') | $rows"
