local t = dofile("tokens.lua"); local who = os.getenv("WHO"); local id = 0; local n = 0
function setup(th) th:set("tid", id); id = id + 1 end
function request() n = n + 1
  local h = {["X-Forwarded-For"] = string.format("%d.%d.%d.%d", 11 + tid, math.floor(n / 65536) % 256, math.floor(n / 256) % 256, n % 256)}
  if t[who] then h["Authorization"] = "Bearer " .. t[who] end
  return wrk.format("GET", nil, h) end
function done(s, l, r) io.write(string.format("RES rps=%.0f p50=%.3f p99=%.3f err=%d n=%d\n", s.requests / (s.duration / 1e6), l:percentile(50) / 1000, l:percentile(99) / 1000, s.errors.status + s.errors.timeout + s.errors.read + s.errors.connect, s.requests)) end
