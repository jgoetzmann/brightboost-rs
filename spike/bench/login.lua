local n = 0; local id = 0
function setup(th) th:set("tid", id); id = id + 1 end
function request() n = n + 1; return wrk.format("POST", "/api/login", {["X-Forwarded-For"] = string.format("%d.%d.%d.%d", 80 + tid + os.time() % 100, os.time() % 256, math.floor(n / 256) % 256, n % 256), ["Content-Type"] = "application/json"}, '{"email":"teacher@school.com","password":"password123"}') end
function done(s, l, r) io.write(string.format("RES rps=%.1f p50=%.3f p99=%.3f err=%d n=%d\n", s.requests / (s.duration / 1e6), l:percentile(50) / 1000, l:percentile(99) / 1000, s.errors.status + s.errors.timeout, s.requests)) end
