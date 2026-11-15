# Protocol benchmark results

These are sequential localhost measurements of this server, not a universal
protocol ranking. The [September 2026 results](historical.md) are preserved
separately.

## November 14-15, 2026 experiment

The comparison used Windows 11 Pro 10.0.26300, an AMD Ryzen 9 6900HX
(8 cores, 16 logical processors), Rust 1.97.1, and an optimized release build.
The server code was at commit `b70985d`; the runner included the affinity and
observation changes accompanying this report. Client and server ran in
the same process on the same machine over localhost without TLS. The machine was
not isolated; other activity and operating-system scheduling could affect the
results.

Each scenario used 10 runs of 10 measured requests per protocol, plus 20
warm-ups per protocol per run: **100 measured responses per protocol** in each
scenario. Protocol order was shuffled per run with the same fixed seed.
Responses were validated; all measured requests succeeded. Warm-ups and the
observation requests are excluded from the latency samples.

The baseline requested zero simulated work. The other scenarios requested 30%
of one logical CPU for 100 ms per request, first with normal scheduling and
then with affinity enabled. Affinity pins a dedicated thread to the first
available logical CPU; it also adds thread and runtime startup per request.
The scenarios ran in that fixed order, not interleaved, so differences between
them cannot be attributed to affinity alone.

### Results

Latency values are microseconds. The intervals are the runner's approximate
95% normal intervals computed from 10 run averages, not from 100 independent
requests; with so few runs and one machine they should be treated cautiously.
The raw files also contain standard deviations and full telemetry.

| Protocol | Baseline mean | Baseline p50 | Baseline p95 | Approx. 95% interval |
|---|---:|---:|---:|---:|
| REST | 135.0 | 129 | 178 | 126.8-143.2 |
| GraphQL | 144.8 | 140 | 188 | 138.3-151.3 |
| SOAP | 105.6 | 103 | 138 | 100.7-110.6 |
| gRPC | 157.9 | 150 | 216 | 144.9-170.9 |
| FIX | 292.9 | 287 | 368 | 282.9-302.8 |
| WebSocket | 57.2 | 51 | 83 | 49.3-65.2 |

| Protocol | 30%, default mean | p50 | p95 | Approx. 95% interval |
|---|---:|---:|---:|---:|
| REST | 108743.1 | 108675 | 112720 | 108364.1-109122.1 |
| GraphQL | 108800.1 | 108750 | 113609 | 108176.6-109423.6 |
| SOAP | 109105.8 | 108864 | 114414 | 108664.8-109546.8 |
| gRPC | 109178.5 | 108971 | 115425 | 108489.3-109867.8 |
| FIX | 109010.9 | 108861 | 114257 | 108398.0-109623.9 |
| WebSocket | 108794.2 | 108748 | 114924 | 108227.4-109361.1 |

| Protocol | 30%, affinity mean | p50 | p95 | Approx. 95% interval |
|---|---:|---:|---:|---:|
| REST | 109303.8 | 108871 | 116343 | 108452.5-110155.0 |
| GraphQL | 109484.0 | 109158 | 115065 | 108976.6-109991.3 |
| SOAP | 109138.2 | 109075 | 115314 | 108360.0-109916.4 |
| gRPC | 109545.1 | 109498 | 114940 | 109042.2-110047.9 |
| FIX | 109908.4 | 109255 | 116253 | 109278.5-110538.4 |
| WebSocket | 109896.3 | 109147 | 116609 | 109070.9-110721.7 |

In the baseline, WebSocket had the lowest observed mean, followed by SOAP;
gRPC's observed mean was higher than SOAP's. In the loaded scenarios, means
were approximately 109 ms and close relative to the uncertainty and the
100 ms requested work. These data do **not** establish that gRPC or any other
protocol is generally fastest. In particular, overlapping individual intervals
alone do not prove equality; a paired analysis and more independent repetitions
would be needed to assess differences. The runner's "winner" line is only the
lowest observed mean, not a significance test.

### What the workload actually did

After each protocol block, the runner sampled the most recent workload
snapshot once. Across the 10 snapshots per protocol, mean observed durations
were 106.9-110.1 ms without affinity and 107.0-109.3 ms with affinity;
mean estimated busy percentages were 27.2-28.0% and 27.3-28.0%, respectively.
The target was 100 ms and 30%. Windows timer wakeups can overshoot, and the
reported busy percentage is a **busy-wall-time estimate**, not measured OS CPU
time. It may include time when the thread was descheduled. These snapshots
are not measurements of every request; OS CPU utilization was not separately
measured in this experiment.

The telemetry endpoint stores one shared last-workload snapshot and repeats it
under every protocol, rather than maintaining independent per-protocol workload
history. The runner reads that snapshot immediately after each sequential
protocol block and verifies its requested settings; the final telemetry dump
alone must not be interpreted as six separate workload measurements.

### Reproduce

From `Rust`, after ensuring ports 18080-18082 are free:

```powershell
cargo build --locked --release --example protocol_benchmark
.\target\release\examples\protocol_benchmark.exe 10 10 4096 0 0 false
.\target\release\examples\protocol_benchmark.exe 10 10 4096 30 100 false
.\target\release\examples\protocol_benchmark.exe 10 10 4096 30 100 true
```

Arguments are `requests_per_run`, `runs`, `payload_bytes`, `cpu_percent`,
`duration_ms`, and `affinity`; the last three default to `0`, `0`, and `false`.
Without arguments, the benchmark uses 1,000 requests per run, 20 runs, and a
4,096-byte payload. Run it with `cargo run --release --example protocol_benchmark`.
On macOS or other unsupported platforms, enforced affinity returns an error.
See the [workload documentation](../README.md) for the controls and maximum
duration. Results will vary with machine load and environment.

The functional BDD workload scenario was checked with
`cargo test --locked --test controlled_workload_steps` before the experiment;
the latency benchmark itself is a separate executable, not a BDD timing test.

Captured standard output, including run order and telemetry:

- [Baseline](2026-11-14-baseline.txt)
- [30%, default scheduling](2026-11-14-default.txt)
- [30%, affinity enabled](2026-11-14-affinity.txt)

These outputs contain aggregate results, not individual latency samples or
per-run averages; the confidence intervals cannot be recomputed from them.

### Comparison limitations

- The runner sends one request at a time; it does not measure concurrent
  throughput, saturation, network latency, or production workload behavior.
- REST, GraphQL, SOAP, gRPC, and WebSocket send a deterministic 4,096-byte
  payload, but FIX sends a fixed heartbeat instead. Responses are fixed
  protocol-specific messages rather than equivalent echoed payloads.
- FIX opens and closes a TCP connection for each request. WebSocket reuses one
  upgraded connection per protocol block; gRPC reuses a channel and the HTTP
  client uses pooling. These are implementation and connection-lifecycle
  differences, not just wire-protocol costs.
- The SOAP implementation performs lightweight XML parsing and does not model
  schema validation, WS-Security, signatures, or typical enterprise processing.
  Its result should not be generalized to SOAP deployments.
- The workload intentionally includes idle time; it does not represent a fixed
  quantity of real business computation or an OS CPU reservation.
