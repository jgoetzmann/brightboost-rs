#!/bin/bash
# load.sh <name> <port> <pid> <conns> <secs>: latency, throughput, CPU per request and memory, per endpoint
name=$1 port=$2 pid=$3 c=$4 secs=$5; th=1; [ "$c" -gt 1 ] && th=2
for e in "none /health" "none /api/ready" "student /api/modules" "student /api/avatar/specialty-status" "teacher /api/teacher/courses" "learner /api/pathways/student/home"; do
  set -- $e; url=http://127.0.0.1:$port$2
  WHO=$1 wrk -t1 -c$c -d1s -s get.lua $url >/dev/null
  a=$(awk '{print $14+$15}' /proc/$pid/stat); r=$(WHO=$1 wrk -t$th -c$c -d${secs}s -s get.lua $url | grep ^RES); b=$(awk '{print $14+$15}' /proc/$pid/stat)
  n=${r##*n=}; echo "$name c=$c $2 $r cpu_ms=$(awk -v d=$((b-a)) -v n=$n 'BEGIN{printf "%.4f", d*10/n}') rss_mb=$(awk '/VmRSS/{printf "%.0f",$2/1024}' /proc/$pid/status)"
done
