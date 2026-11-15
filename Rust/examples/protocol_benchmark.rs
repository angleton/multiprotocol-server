use std::{
    env,
    time::{Duration, Instant},
};

use bdd_rust_multiprotocol_server::{
    hello::{hello_client::HelloClient, HelloRequest},
    workload::MAX_WORKLOAD_DURATION,
};
use rand::{seq::SliceRandom, SeedableRng};
use reqwest::Client;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const HTTP_BASE: &str = "http://127.0.0.1:18080";
const GRPC_ENDPOINT: &str = "http://127.0.0.1:18081";
const FIX_ENDPOINT: &str = "127.0.0.1:18082";
const WEBSOCKET_ENDPOINT: &str = "ws://127.0.0.1:18080/ws";
const WARMUP_REQUESTS: usize = 20;
const DEFAULT_ITERATIONS: usize = 1_000;
const DEFAULT_RUNS: usize = 20;
const DEFAULT_PAYLOAD_BYTES: usize = 4_096;
const DEFAULT_CPU_PERCENT: u8 = 0;
const DEFAULT_DURATION_MS: u64 = 0;

#[derive(Clone, Copy)]
struct Workload {
    cpu_percent: u8,
    duration_ms: u64,
    affinity: bool,
}

impl Workload {
    fn http(self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        request
            .header("x-workload-cpu-percent", self.cpu_percent.to_string())
            .header("x-workload-duration-ms", self.duration_ms.to_string())
            .header("x-workload-affinity", self.affinity.to_string())
    }
}

#[derive(Default)]
struct Stats {
    samples_us: Vec<u128>,
    run_averages_us: Vec<f64>,
    failures: usize,
    workload_observations: Vec<(f64, f64)>,
}

impl Stats {
    fn record(&mut self, started: Instant, success: bool) {
        if success {
            self.samples_us.push(started.elapsed().as_micros());
        } else {
            self.failures += 1;
        }
    }

    fn extend(&mut self, mut other: Stats) {
        if !other.samples_us.is_empty() {
            self.run_averages_us.push(other.average());
        }
        self.samples_us.append(&mut other.samples_us);
        self.failures += other.failures;
        self.workload_observations
            .append(&mut other.workload_observations);
    }

    fn average(&self) -> f64 {
        if self.samples_us.is_empty() {
            0.0
        } else {
            self.samples_us.iter().sum::<u128>() as f64 / self.samples_us.len() as f64
        }
    }

    fn standard_deviation(&self) -> f64 {
        if self.samples_us.len() < 2 {
            return 0.0;
        }
        let average = self.average();
        let squared_differences = self
            .samples_us
            .iter()
            .map(|sample| (*sample as f64 - average).powi(2))
            .sum::<f64>();
        (squared_differences / (self.samples_us.len() - 1) as f64).sqrt()
    }

    fn confidence_interval_95(&self) -> (f64, f64) {
        if self.run_averages_us.is_empty() {
            return (0.0, 0.0);
        }
        let average = self.run_averages_us.iter().sum::<f64>() / self.run_averages_us.len() as f64;
        let variance = if self.run_averages_us.len() < 2 {
            0.0
        } else {
            self.run_averages_us
                .iter()
                .map(|sample| (sample - average).powi(2))
                .sum::<f64>()
                / (self.run_averages_us.len() - 1) as f64
        };
        let margin = 1.96 * variance.sqrt() / (self.run_averages_us.len() as f64).sqrt();
        (average - margin, average + margin)
    }

    fn percentile(&self, percentile: usize) -> u128 {
        if self.samples_us.is_empty() {
            return 0;
        }
        let mut samples = self.samples_us.clone();
        samples.sort_unstable();
        let index = (samples.len() - 1) * percentile / 100;
        samples[index]
    }
}

#[tokio::main]
async fn main() {
    let iterations = env::args()
        .nth(1)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_ITERATIONS);
    let runs = env::args()
        .nth(2)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_RUNS);
    let payload_size = env::args()
        .nth(3)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_PAYLOAD_BYTES);
    let cpu_percent = env::args()
        .nth(4)
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(DEFAULT_CPU_PERCENT);
    let duration_ms = env::args()
        .nth(5)
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_DURATION_MS);
    let affinity = env::args()
        .nth(6)
        .map(|value| {
            value
                .parse::<bool>()
                .expect("affinity must be true or false")
        })
        .unwrap_or(false);
    assert!(
        cpu_percent <= 100,
        "CPU percentage must be between 0 and 100"
    );
    let workload = Workload {
        cpu_percent,
        duration_ms,
        affinity,
    };
    let payload = generate_payload(payload_size);
    let soap_request = soap_request(&payload);
    let server_address = "127.0.0.1:18080".parse().unwrap();

    tokio::spawn(async move {
        bdd_rust_multiprotocol_server::run(server_address).await;
    });
    wait_for_http().await;

    let client = Client::new();
    let mut results = [
        ("REST", Stats::default()),
        ("GraphQL", Stats::default()),
        ("SOAP", Stats::default()),
        ("gRPC", Stats::default()),
        ("FIX", Stats::default()),
        ("WebSocket", Stats::default()),
    ];
    let mut randomizer = rand::rngs::StdRng::seed_from_u64(0xBDD_2026);

    for run in 0..runs {
        let mut order = ["REST", "GraphQL", "SOAP", "gRPC", "FIX", "WebSocket"];
        order.shuffle(&mut randomizer);
        println!("run {}/{}: {}", run + 1, runs, order.join(", "));

        for protocol in order {
            let mut stats = match protocol {
                "REST" => benchmark_rest(&client, iterations, &payload, workload).await,
                "GraphQL" => benchmark_graphql(&client, iterations, &payload, workload).await,
                "SOAP" => benchmark_soap(&client, iterations, &soap_request, workload).await,
                "gRPC" => benchmark_grpc(iterations, &payload, workload).await,
                "FIX" => benchmark_fix(iterations, workload).await,
                "WebSocket" => benchmark_websocket(iterations, &payload, workload).await,
                _ => unreachable!(),
            };
            if stats.failures == 0 && !stats.samples_us.is_empty() {
                let telemetry: serde_json::Value = client
                    .get(format!("{HTTP_BASE}/telemetry"))
                    .send()
                    .await
                    .expect("failed to retrieve workload observation")
                    .error_for_status()
                    .expect("workload observation request failed")
                    .json()
                    .await
                    .expect("failed to decode workload observation");
                stats.workload_observations.push(
                    workload_observation(&telemetry, protocol, workload)
                        .expect("workload observation does not match request"),
                );
            }
            results
                .iter_mut()
                .find(|(name, _)| *name == protocol)
                .expect("unknown protocol")
                .1
                .extend(stats);
        }
    }

    println!("Protocol benchmark ({runs} runs x {iterations} requests each; payload {payload_size} bytes; workload {cpu_percent}% for {duration_ms} ms; affinity {affinity}; {WARMUP_REQUESTS} warm-ups excluded)");
    println!("protocol | samples | average_us | median_us | p95_us | 95%_ci_us       | stddev_us | failures");
    println!("---------|---------|------------|-----------|--------|------------------|-----------|---------");
    for (protocol, stats) in &results {
        let (ci_low, ci_high) = stats.confidence_interval_95();
        println!(
            "{protocol:10} | {:7} | {:10.1} | {:9} | {:6} | {:6.1} - {:6.1} | {:9.1} | {}",
            stats.samples_us.len(),
            stats.average(),
            stats.percentile(50),
            stats.percentile(95),
            ci_low,
            ci_high,
            stats.standard_deviation(),
            stats.failures
        );
    }

    println!("Workload observations (one last-request snapshot per protocol per run; busy time is an estimate):");
    println!("protocol | samples | mean_duration_ms | mean_busy_percent | min_busy_percent | max_busy_percent");
    for (protocol, stats) in &results {
        let observations = &stats.workload_observations;
        if observations.is_empty() {
            println!("{protocol:10} | 0 | unavailable");
            continue;
        }
        let count = observations.len() as f64;
        let mean_duration = observations
            .iter()
            .map(|(duration, _)| duration)
            .sum::<f64>()
            / count;
        let mean_busy = observations.iter().map(|(_, busy)| busy).sum::<f64>() / count;
        let min_busy = observations
            .iter()
            .map(|(_, busy)| *busy)
            .fold(f64::INFINITY, f64::min);
        let max_busy = observations
            .iter()
            .map(|(_, busy)| *busy)
            .fold(f64::NEG_INFINITY, f64::max);
        println!("{protocol:10} | {:7} | {mean_duration:16.1} | {mean_busy:17.1} | {min_busy:16.1} | {max_busy:16.1}", observations.len());
    }

    let winner = results
        .iter()
        .filter(|(_, stats)| stats.failures == 0)
        .min_by(|(_, left), (_, right)| left.average().total_cmp(&right.average()))
        .map(|(protocol, _)| *protocol)
        .unwrap_or("none");
    println!("winner (lowest average latency with zero failures): {winner}");

    let telemetry: serde_json::Value = client
        .get(format!("{HTTP_BASE}/telemetry"))
        .send()
        .await
        .expect("failed to fetch telemetry")
        .json()
        .await
        .expect("failed to decode telemetry");
    println!("server telemetry:");
    println!("{}", serde_json::to_string_pretty(&telemetry).unwrap());
}

fn workload_observation(
    telemetry: &serde_json::Value,
    protocol: &str,
    workload: Workload,
) -> Result<(f64, f64), String> {
    let snapshot = &telemetry["protocols"][protocol.to_ascii_lowercase()]["workload"];
    let duration_ms = workload
        .duration_ms
        .min(MAX_WORKLOAD_DURATION.as_millis() as u64);
    if snapshot["target_cpu_percent"].as_u64() != Some(u64::from(workload.cpu_percent))
        || snapshot["target_duration_ms"].as_u64() != Some(duration_ms)
        || snapshot["affinity_cpu"].is_number() != workload.affinity
    {
        return Err(format!("{protocol}: {snapshot}"));
    }
    let duration = snapshot["observed_duration_ms"]
        .as_f64()
        .ok_or_else(|| format!("{protocol}: missing observed duration"))?;
    let busy = snapshot["observed_cpu_percent"]
        .as_f64()
        .ok_or_else(|| format!("{protocol}: missing observed busy percentage"))?;
    Ok((duration, busy))
}

fn generate_payload(size: usize) -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    (0..size)
        .map(|index| ALPHABET[index % ALPHABET.len()] as char)
        .collect()
}

fn soap_request(payload: &str) -> String {
    format!(
        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><PingRequest><Message>{payload}</Message></PingRequest></soap:Body></soap:Envelope>"
    )
}

async fn wait_for_http() {
    let client = Client::new();
    for _ in 0..100 {
        if client
            .get(format!("{HTTP_BASE}/health"))
            .send()
            .await
            .is_ok()
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("server did not become ready");
}

async fn benchmark_rest(
    client: &Client,
    iterations: usize,
    payload: &str,
    workload: Workload,
) -> Stats {
    let mut stats = Stats::default();
    for _ in 0..WARMUP_REQUESTS {
        let _ = workload
            .http(
                client
                    .get(format!("{HTTP_BASE}/hello"))
                    .query(&[("payload", payload)]),
            )
            .send()
            .await;
    }
    for _ in 0..iterations {
        let started = Instant::now();
        let success = match workload
            .http(
                client
                    .get(format!("{HTTP_BASE}/hello"))
                    .query(&[("payload", payload)]),
            )
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => response
                .text()
                .await
                .map(|body| body == "REST message")
                .unwrap_or(false),
            _ => false,
        };
        stats.record(started, success);
    }
    stats
}

async fn benchmark_graphql(
    client: &Client,
    iterations: usize,
    payload: &str,
    workload: Workload,
) -> Stats {
    let mut stats = Stats::default();
    let request = serde_json::json!({
        "query": "query($payload: String!) { hello(payload: $payload) }",
        "variables": {"payload": payload}
    });
    for _ in 0..WARMUP_REQUESTS {
        let _ = workload
            .http(client.post(format!("{HTTP_BASE}/graphql")).json(&request))
            .send()
            .await;
    }
    for _ in 0..iterations {
        let started = Instant::now();
        let success = match workload
            .http(client.post(format!("{HTTP_BASE}/graphql")).json(&request))
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => response
                .json::<serde_json::Value>()
                .await
                .map(|body| body["errors"].is_null() && body["data"]["hello"] == "GraphQL message")
                .unwrap_or(false),
            _ => false,
        };
        stats.record(started, success);
    }
    stats
}

async fn benchmark_soap(
    client: &Client,
    iterations: usize,
    request: &str,
    workload: Workload,
) -> Stats {
    let mut stats = Stats::default();
    for _ in 0..WARMUP_REQUESTS {
        let _ = workload
            .http(
                client
                    .post(format!("{HTTP_BASE}/soap"))
                    .header("content-type", "text/xml")
                    .body(request.to_owned()),
            )
            .send()
            .await;
    }
    for _ in 0..iterations {
        let started = Instant::now();
        let success = match workload
            .http(
                client
                    .post(format!("{HTTP_BASE}/soap"))
                    .header("content-type", "text/xml")
                    .body(request.to_owned()),
            )
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => response
                .text()
                .await
                .map(|body| body.contains("<Message>SOAP message</Message>"))
                .unwrap_or(false),
            _ => false,
        };
        stats.record(started, success);
    }
    stats
}

async fn benchmark_grpc(iterations: usize, payload: &str, workload: Workload) -> Stats {
    let mut client = HelloClient::connect(GRPC_ENDPOINT)
        .await
        .expect("failed to connect to gRPC server");
    for _ in 0..WARMUP_REQUESTS {
        let _ = client
            .say_hello(workload_grpc_request("warmup", payload, workload))
            .await;
    }
    let mut stats = Stats::default();
    for _ in 0..iterations {
        let started = Instant::now();
        let success = client
            .say_hello(workload_grpc_request("benchmark", payload, workload))
            .await
            .map(|response| response.into_inner().message == "gRPC message")
            .unwrap_or(false);
        stats.record(started, success);
    }
    stats
}

fn workload_grpc_request(
    name: &str,
    payload: &str,
    workload: Workload,
) -> tonic::Request<HelloRequest> {
    let mut request = tonic::Request::new(HelloRequest {
        name: name.to_string(),
        payload: payload.to_string(),
    });
    request.metadata_mut().insert(
        "x-workload-cpu-percent",
        workload.cpu_percent.to_string().parse().unwrap(),
    );
    request.metadata_mut().insert(
        "x-workload-duration-ms",
        workload.duration_ms.to_string().parse().unwrap(),
    );
    request.metadata_mut().insert(
        "x-workload-affinity",
        workload.affinity.to_string().parse().unwrap(),
    );
    request
}

async fn benchmark_fix(iterations: usize, workload: Workload) -> Stats {
    let heartbeat = fix_heartbeat(workload);
    let mut stats = Stats::default();
    for _ in 0..WARMUP_REQUESTS {
        let _ = fix_request(&heartbeat).await;
    }
    for _ in 0..iterations {
        let started = Instant::now();
        let success = fix_request(&heartbeat).await;
        stats.record(started, success);
    }
    stats
}

fn fix_heartbeat(workload: Workload) -> Vec<u8> {
    let body = format!(
        "35=0\x019000={}\x019001={}\x019002={}\x01",
        workload.cpu_percent, workload.duration_ms, workload.affinity
    );
    let mut message = format!("8=FIX.4.4\x019={}\x01{body}", body.len()).into_bytes();
    let checksum = message.iter().map(|byte| u32::from(*byte)).sum::<u32>() % 256;
    message.extend_from_slice(format!("10={checksum:03}\x01\n").as_bytes());
    message
}

async fn fix_request(request: &[u8]) -> bool {
    let Ok(mut stream) = TcpStream::connect(FIX_ENDPOINT).await else {
        return false;
    };
    if stream.write_all(request).await.is_err() {
        return false;
    }
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.is_ok()
        && response.starts_with(b"8=FIX.4.4")
        && response.windows(4).any(|field| field == b"35=0")
}

async fn benchmark_websocket(iterations: usize, payload: &str, workload: Workload) -> Stats {
    let request = workload_websocket_request(workload);
    let (mut socket, _) = match connect_async(request).await {
        Ok(connection) => connection,
        Err(error) => {
            eprintln!("WebSocket benchmark connection failed: {error}");
            return Stats {
                failures: WARMUP_REQUESTS + iterations,
                ..Stats::default()
            };
        }
    };
    for _ in 0..WARMUP_REQUESTS {
        let _ = websocket_request(&mut socket, payload).await;
    }
    let mut stats = Stats::default();
    for _ in 0..iterations {
        let started = Instant::now();
        let success = websocket_request(&mut socket, payload).await;
        stats.record(started, success);
    }
    let _ = socket.close(None).await;
    stats
}

fn workload_websocket_request(
    workload: Workload,
) -> tokio_tungstenite::tungstenite::http::Request<()> {
    let mut request = WEBSOCKET_ENDPOINT.into_client_request().unwrap();
    request.headers_mut().insert(
        "x-workload-cpu-percent",
        workload.cpu_percent.to_string().parse().unwrap(),
    );
    request.headers_mut().insert(
        "x-workload-duration-ms",
        workload.duration_ms.to_string().parse().unwrap(),
    );
    request.headers_mut().insert(
        "x-workload-affinity",
        workload.affinity.to_string().parse().unwrap(),
    );
    request
}

async fn websocket_request(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    payload: &str,
) -> bool {
    use futures_util::{SinkExt, StreamExt};

    if socket
        .send(Message::Text(payload.to_owned().into()))
        .await
        .is_err()
    {
        return false;
    }
    matches!(
        socket.next().await,
        Some(Ok(Message::Text(response))) if response == "WebSocket message"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workload_settings_reach_each_transport() {
        for affinity in [false, true] {
            let workload = Workload {
                cpu_percent: 30,
                duration_ms: 20,
                affinity,
            };
            let expected = affinity.to_string();
            let http = workload.http(Client::new().get(HTTP_BASE)).build().unwrap();
            assert_eq!(http.headers()["x-workload-cpu-percent"], "30");
            assert_eq!(http.headers()["x-workload-duration-ms"], "20");
            assert_eq!(http.headers()["x-workload-affinity"], expected.as_str());

            let grpc = workload_grpc_request("test", "payload", workload);
            assert_eq!(grpc.metadata().get("x-workload-cpu-percent").unwrap(), "30");
            assert_eq!(grpc.metadata().get("x-workload-duration-ms").unwrap(), "20");
            assert_eq!(
                grpc.metadata().get("x-workload-affinity").unwrap(),
                expected.as_str()
            );

            let websocket = workload_websocket_request(workload);
            assert_eq!(websocket.headers()["x-workload-cpu-percent"], "30");
            assert_eq!(websocket.headers()["x-workload-duration-ms"], "20");
            assert_eq!(
                websocket.headers()["x-workload-affinity"],
                expected.as_str()
            );

            let fix = fix_heartbeat(workload);
            let text = std::str::from_utf8(&fix).unwrap();
            assert!(text.contains(&format!("9000=30\x019001=20\x019002={expected}\x01")));
            let body_start = text.find("35=0\x01").unwrap();
            let checksum_start = text.find("10=").unwrap();
            assert!(text.starts_with(&format!(
                "8=FIX.4.4\x019={}\x01",
                checksum_start - body_start
            )));
            let checksum: u32 = text[checksum_start + 3..checksum_start + 6]
                .parse()
                .unwrap();
            assert_eq!(
                checksum,
                fix[..checksum_start]
                    .iter()
                    .map(|byte| u32::from(*byte))
                    .sum::<u32>()
                    % 256
            );
        }
    }

    #[test]
    fn observation_requires_requested_workload_and_affinity() {
        let workload = Workload {
            cpu_percent: 30,
            duration_ms: 20,
            affinity: true,
        };
        let mut telemetry = serde_json::json!({
            "protocols": { "grpc": { "workload": {
                "target_cpu_percent": 30,
                "target_duration_ms": 20,
                "observed_duration_ms": 31,
                "observed_cpu_percent": 19.5,
                "affinity_cpu": 0
            } } }
        });
        assert_eq!(
            workload_observation(&telemetry, "gRPC", workload).unwrap(),
            (31.0, 19.5)
        );
        telemetry["protocols"]["grpc"]["workload"]["affinity_cpu"] = serde_json::Value::Null;
        assert!(workload_observation(&telemetry, "gRPC", workload).is_err());
        telemetry["protocols"]["grpc"]["workload"]["target_duration_ms"] = 0.into();
        assert!(workload_observation(&telemetry, "gRPC", workload).is_err());
    }
}
