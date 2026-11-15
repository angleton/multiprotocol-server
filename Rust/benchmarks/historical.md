# Historical protocol benchmarks

These tables were previously recorded in the Rust README on September 7, 2026.
They predate the updated workload duty-cycle behavior, affinity support, and
the current benchmark runner. They are historical context, not directly
comparable to the [new experiment](README.md). Original per-request data and
machine details were not recorded in the README.

## Workload-free baseline

The historical release benchmark recorded 20 runs of 1,000 measured requests
per protocol, 20 warm-ups per protocol per run, a 4,096-byte generated
payload, randomized protocol order using a fixed seed, and response-content
validation. All 20,000 measured requests per protocol succeeded.

```text
protocol | samples | average_us | median_us | p95_us | 95%_ci_us       | stddev_us | failures
---------|---------|------------|-----------|--------|------------------|-----------|---------
WebSocket |   20000 |       64.6 |        61 |    103 |   60.6 -   68.6 |      27.4 | 0
SOAP     |   20000 |      116.0 |       111 |    172 |  107.1 -  124.9 |      36.2 | 0
REST     |   20000 |      145.9 |       139 |    223 |  134.4 -  157.4 |      41.5 | 0
GraphQL  |   20000 |      158.8 |       159 |    231 |  146.9 -  170.8 |      43.9 | 0
gRPC     |   20000 |      173.5 |       166 |    248 |  164.2 -  182.7 |      45.0 | 0
FIX      |   20000 |      464.1 |       352 |    555 |  434.9 -  493.3 |    1207.6 | 0
```

## Equalized workload

The historical workload experiment recorded 20 runs of 50 measured requests
per protocol, 20 warm-ups per protocol per run, a 4,096-byte payload, and a
requested 3% duty cycle for 10 ms. Responses were validated and all 1,000
measured requests per protocol succeeded.

```text
protocol | samples | average_us | median_us | p95_us | 95%_ci_us       | stddev_us | failures
---------|---------|------------|-----------|--------|------------------|-----------|---------
gRPC     |    1000 |    16430.4 |     16432 |  20014 | 16200.1 - 16660.7 |    2076.3 | 0
REST     |    1000 |    16437.9 |     16396 |  19110 | 16253.8 - 16622.1 |    1776.5 | 0
WebSocket |    1000 |    16448.8 |     16536 |  19067 | 16076.7 - 16820.9 |    2030.9 | 0
FIX      |    1000 |    16502.3 |     16386 |  19234 | 16255.8 - 16748.9 |    2196.8 | 0
GraphQL  |    1000 |    16516.9 |     16544 |  19094 | 16231.7 - 16802.0 |    1903.3 | 0
SOAP     |    1000 |    16636.8 |     16536 |  19057 | 16543.5 - 16730.1 |    1643.5 | 0
```

The historical README cautioned that the 10 ms workload dominated protocol
overhead and that the observed gRPC and WebSocket ordering did not establish
which was faster. Likewise, these results do not establish a general
gRPC-over-SOAP or SOAP-over-gRPC advantage. The original implementation
differences, including FIX connection setup, persistent WebSocket connections,
and lightweight SOAP processing, were part of the measured costs.
