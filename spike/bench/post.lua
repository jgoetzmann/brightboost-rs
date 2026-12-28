local d = dofile("w-" .. os.getenv("RUN") .. ".lua"); local id = 0; local n = -1
function setup(th) th:set("tid", id); th:set("nth", tonumber(os.getenv("TH"))); id = id + 1 end
function request() n = n + 1; local k = n * nth + tid; local i = k % #d.t; local a = math.floor(k / #d.t) % #d.a
  return wrk.format("POST", "/api/progress/complete-activity", {["X-Forwarded-For"] = string.format("%d.%d.%d.%d", 40 + tid, math.floor(n / 65536) % 256, math.floor(n / 256) % 256, n % 256), ["Authorization"] = "Bearer " .. d.t[i + 1], ["Content-Type"] = "application/json"}, d.a[a + 1]) end
function done(s, l, r) io.write(string.format("RES rps=%.0f p50=%.3f p99=%.3f err=%d n=%d\n", s.requests / (s.duration / 1e6), l:percentile(50) / 1000, l:percentile(99) / 1000, s.errors.status + s.errors.timeout + s.errors.read + s.errors.connect, s.requests)) end
