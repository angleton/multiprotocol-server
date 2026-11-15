use std::time::{Duration, Instant};

use bdd_rust_multiprotocol_server::hello::{hello_client::HelloClient, HelloRequest};
use cucumber::{given, then, when, World};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::Value;
use sysinfo::System;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinHandle,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};
use tonic::Request;

const MAX_STARTUP_CPU_PERCENT: f32 = 20.0;
const RESOURCE_WAIT_TIMEOUT_SECS: u64 = 30;

const PROTOCOLS: [&str; 6] = ["fix", "grpc", "graphql", "rest", "soap", "websocket"];

#[derive(Debug, Default, World)]
struct ControlledWorkloadWorld {
    server_handle: Option<JoinHandle<()>>,
    target_cpu_percent: Option<u8>,
    target_duration_ms: Option<u64>,
    responses_succeeded: bool,
    workloads: Vec<(bool, Value)>,
}

async fn wait_for_system_resources() {
    let start = tokio::time::Instant::now();

    loop {
        let mut system = System::new();
        system.refresh_cpu();
        tokio::time::sleep(Duration::from_millis(500)).await;
        system.refresh_cpu();

        let cpu_percent = system.global_cpu_info().cpu_usage();

        if cpu_percent <= MAX_STARTUP_CPU_PERCENT {
            println!("System resources available: CPU usage is {cpu_percent:.1}%");
            return;
        }

        println!(
            "Waiting for system resource: CPU usage is {cpu_percent:.1}% \
             (target: <= {MAX_STARTUP_CPU_PERCENT:.1}%)"
        );

        if start.elapsed().as_secs() >= RESOURCE_WAIT_TIMEOUT_SECS {
            panic!(
                "Timed out waiting for system resources: CPU usage remained \
                 above {MAX_STARTUP_CPU_PERCENT:.1}%"
            );
        }
    }
}

#[given("the server is running")]
async fn server_is_running(world: &mut ControlledWorkloadWorld) {
    wait_for_system_resources().await;

    let address = "127.0.0.1:8080".parse().unwrap();
    let listener = bdd_rust_multiprotocol_server::bind_http(address)
        .await
        .expect("Cannot start test server: port 8080 is already in use. Stop the standalone server (`cargo run`) before running BDD tests.");

    let handle = tokio::spawn(async move {
        bdd_rust_multiprotocol_server::run_with_listener(address, listener).await;
    });

    world.server_handle = Some(handle);
    tokio::time::sleep(Duration::from_millis(500)).await;
}

#[given(expr = "I request a target CPU load of {int} percent for {int} milliseconds")]
async fn request_target_load(
    world: &mut ControlledWorkloadWorld,
    target_cpu_percent: u8,
    target_duration_ms: u64,
) {
    world.target_cpu_percent = Some(target_cpu_percent);
    world.target_duration_ms = Some(target_duration_ms);
}

#[when("I send the controlled workload through every protocol")]
async fn send_controlled_workload(world: &mut ControlledWorkloadWorld) {
    let client = Client::new();
    let cpu = world.target_cpu_percent.unwrap();
    let duration = world.target_duration_ms.unwrap();

    let supports_affinity = cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "netbsd"
    ));
    for (affinity, protocol) in [None, Some(false), Some(true)]
        .into_iter()
        .flat_map(|affinity| {
            PROTOCOLS
                .into_iter()
                .map(move |protocol| (affinity, protocol))
        })
    {
        if affinity == Some(true) && !supports_affinity {
            continue;
        }
        // Clear the shared last-workload snapshot before each protocol request.
        let reset = client
            .get("http://127.0.0.1:8080/hello")
            .header("x-workload-cpu-percent", "0")
            .header("x-workload-duration-ms", "0")
            .send()
            .await
            .expect("reset workload telemetry");
        assert!(reset.status().is_success());
        let duration_ms = duration;
        let started = Instant::now();
        match protocol {
            "fix" => {
                let mut stream = TcpStream::connect("127.0.0.1:8082").await.unwrap();
                let affinity_field = affinity
                    .map(|value| format!("9002={value}\x01"))
                    .unwrap_or_default();
                let request = format!(
                    "8=FIX.4.4\x0135=0\x019000={cpu}\x019001={duration_ms}\x01{affinity_field}\n"
                );
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = Vec::new();
                stream.read_to_end(&mut response).await.unwrap();
                assert!(String::from_utf8(response).unwrap().contains("35=0"));
            }
            "grpc" => {
                let mut grpc = HelloClient::connect("http://127.0.0.1:8081").await.unwrap();
                let mut request = Request::new(HelloRequest {
                    name: "test".into(),
                    payload: String::new(),
                });
                request
                    .metadata_mut()
                    .insert("x-workload-cpu-percent", cpu.to_string().parse().unwrap());
                request.metadata_mut().insert(
                    "x-workload-duration-ms",
                    duration_ms.to_string().parse().unwrap(),
                );
                if let Some(affinity) = affinity {
                    request
                        .metadata_mut()
                        .insert("x-workload-affinity", affinity.to_string().parse().unwrap());
                }
                let response = grpc
                    .say_hello(request)
                    .await
                    .expect("gRPC workload request")
                    .into_inner();
                assert_eq!(response.message, "gRPC message");
            }
            "websocket" => {
                let mut request = "ws://127.0.0.1:8080/ws".into_client_request().unwrap();
                request
                    .headers_mut()
                    .insert("x-workload-cpu-percent", cpu.to_string().parse().unwrap());
                request.headers_mut().insert(
                    "x-workload-duration-ms",
                    duration_ms.to_string().parse().unwrap(),
                );
                if let Some(affinity) = affinity {
                    request
                        .headers_mut()
                        .insert("x-workload-affinity", affinity.to_string().parse().unwrap());
                }
                let (mut socket, _) = connect_async(request).await.unwrap();
                socket.send(Message::Text("test".into())).await.unwrap();
                assert_eq!(
                    socket.next().await.unwrap().unwrap().into_text().unwrap(),
                    "WebSocket message"
                );
                let telemetry = client
                    .get("http://127.0.0.1:8080/telemetry")
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                assert_eq!(
                    telemetry["protocols"]["websocket"]["workload"]["target_duration_ms"],
                    duration_ms
                );
                assert_eq!(
                    telemetry["protocols"]["websocket"]["workload"]["affinity_cpu"].is_number(),
                    affinity.unwrap_or(false)
                );
                let reset = client
                    .get("http://127.0.0.1:8080/hello")
                    .header("x-workload-cpu-percent", "0")
                    .header("x-workload-duration-ms", "0")
                    .send()
                    .await
                    .unwrap();
                assert!(reset.status().is_success());
                socket
                    .send(Message::Text("test again".into()))
                    .await
                    .unwrap();
                assert_eq!(
                    socket.next().await.unwrap().unwrap().into_text().unwrap(),
                    "WebSocket message"
                );
            }
            _ => {
                let request = match protocol {
                    "rest" => client.get("http://127.0.0.1:8080/hello"),
                    "graphql" => client.post("http://127.0.0.1:8080/graphql")
                        .json(&serde_json::json!({"query": "{ hello }"})),
                    "soap" => client.post("http://127.0.0.1:8080/soap")
                        .header("content-type", "text/xml")
                        .body("<Envelope><Body><PingRequest><Message>test</Message></PingRequest></Body></Envelope>"),
                    _ => unreachable!(),
                };
                let request = request
                    .header("x-workload-cpu-percent", cpu.to_string())
                    .header("x-workload-duration-ms", duration_ms.to_string());
                let request = if let Some(affinity) = affinity {
                    request.header("x-workload-affinity", affinity.to_string())
                } else {
                    request
                };
                let response = request.send().await.expect("HTTP workload request");
                assert!(response.status().is_success(), "{protocol} request failed");
                let body = response.text().await.unwrap();
                match protocol {
                    "rest" => assert_eq!(body, "REST message"),
                    "graphql" => {
                        let json: Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(json["data"]["hello"], "GraphQL message");
                        assert!(json.get("errors").is_none());
                    }
                    "soap" => assert!(body.contains("SOAP message")),
                    _ => unreachable!(),
                }
            }
        }
        assert!(
            started.elapsed() >= Duration::from_millis(duration_ms),
            "{protocol} returned before completing the workload"
        );

        let telemetry = client
            .get("http://127.0.0.1:8080/telemetry")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        world.workloads.push((
            affinity.unwrap_or(false),
            telemetry["protocols"][protocol]["workload"].clone(),
        ));
    }

    let active_client = client.clone();
    let active = tokio::spawn(async move {
        active_client
            .get("http://127.0.0.1:8080/hello")
            .header("x-workload-cpu-percent", "30")
            .header("x-workload-duration-ms", "1000")
            .send()
            .await
            .expect("active workload request")
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !active.is_finished(),
        "workload finished before health check"
    );
    let health = tokio::time::timeout(
        Duration::from_millis(400),
        client.get("http://127.0.0.1:8080/health").send(),
    )
    .await
    .expect("health endpoint blocked by workload")
    .expect("health request");
    assert_eq!(health.text().await.unwrap(), "ok");
    assert!(active.await.unwrap().status().is_success());

    for (cpu, duration, affinity) in [
        (Some("3"), Some("1"), Some("invalid")),
        (Some("101"), Some("1"), None),
        (Some("3"), Some("invalid"), None),
        (Some("3"), None, None),
        (None, Some("1"), None),
    ] {
        let fields = [
            ("x-workload-cpu-percent", cpu),
            ("x-workload-duration-ms", duration),
            ("x-workload-affinity", affinity),
        ];
        for (path, body) in [
            ("/hello", None),
            ("/graphql", Some(r#"{"query":"{ hello }"}"#)),
            ("/soap", Some("<Envelope/>")),
        ] {
            let mut request = match body {
                Some(body) => client
                    .post(format!("http://127.0.0.1:8080{path}"))
                    .header(
                        "content-type",
                        if path == "/graphql" {
                            "application/json"
                        } else {
                            "text/xml"
                        },
                    )
                    .body(body),
                None => client.get(format!("http://127.0.0.1:8080{path}")),
            };
            for (name, value) in fields {
                if let Some(value) = value {
                    request = request.header(name, value);
                }
            }
            let response = request.send().await.unwrap();
            assert_eq!(
                response.status(),
                reqwest::StatusCode::BAD_REQUEST,
                "{path} {fields:?}"
            );
        }

        let mut grpc = HelloClient::connect("http://127.0.0.1:8081").await.unwrap();
        let mut request = Request::new(HelloRequest {
            name: "test".into(),
            payload: String::new(),
        });
        for (name, value) in fields {
            if let Some(value) = value {
                request.metadata_mut().insert(name, value.parse().unwrap());
            }
        }
        assert_eq!(
            grpc.say_hello(request).await.unwrap_err().code(),
            tonic::Code::InvalidArgument,
            "gRPC {fields:?}"
        );

        let mut stream = TcpStream::connect("127.0.0.1:8082").await.unwrap();
        let mut message = String::from("8=FIX.4.4\x0135=0\x01");
        for (tag, value) in [("9000", cpu), ("9001", duration), ("9002", affinity)] {
            if let Some(value) = value {
                message.push_str(&format!("{tag}={value}\x01"));
            }
        }
        message.push('\n');
        stream.write_all(message.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        assert!(
            String::from_utf8(response).unwrap().contains("35=3"),
            "FIX {fields:?}"
        );

        let mut request = "ws://127.0.0.1:8080/ws".into_client_request().unwrap();
        for (name, value) in fields {
            if let Some(value) = value {
                request.headers_mut().insert(name, value.parse().unwrap());
            }
        }
        match connect_async(request).await {
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
                assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
            }
            other => panic!("expected WebSocket bad request for {fields:?}, got {other:?}"),
        }
    }
    world.responses_succeeded = true;
}

#[then("every protocol response should succeed")]
async fn every_protocol_response_should_succeed(world: &mut ControlledWorkloadWorld) {
    assert!(world.responses_succeeded);
}

#[then(expr = "telemetry should report the requested {int} percent load for {int} milliseconds")]
async fn telemetry_should_report_requested_load(
    world: &mut ControlledWorkloadWorld,
    target_cpu_percent: u8,
    target_duration_ms: u64,
) {
    let modes = if cfg!(any(
        target_os = "linux",
        target_os = "android",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "netbsd"
    )) {
        3
    } else {
        2
    };
    assert_eq!(world.workloads.len(), PROTOCOLS.len() * modes);
    for (affinity, workload) in &world.workloads {
        assert_eq!(workload["target_cpu_percent"], target_cpu_percent);
        assert_eq!(workload["target_duration_ms"], target_duration_ms);
        assert_eq!(workload["affinity_cpu"].is_number(), *affinity);
        assert!(
            workload["observed_duration_ms"]
                .as_u64()
                .expect("missing observed workload duration")
                >= target_duration_ms
        );
        let actual_cpu_percent = workload["observed_cpu_percent"]
            .as_f64()
            .expect("missing observed CPU utilization");
        assert!((actual_cpu_percent - f64::from(target_cpu_percent)).abs() <= 1.0);
    }
}

#[tokio::test]
async fn controlled_workload_feature() {
    ControlledWorkloadWorld::cucumber()
        .with_default_cli()
        .run("./features/controlled_workload.feature")
        .await;
}
