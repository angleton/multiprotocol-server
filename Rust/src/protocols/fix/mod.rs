use std::{io, net::SocketAddr};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

use crate::telemetry::Telemetry;

pub(crate) async fn serve(addr: SocketAddr, telemetry: Telemetry) {
    let listener = TcpListener::bind(addr)
        .await
        .expect("FIX server failed to bind address");

    loop {
        let (stream, _) = listener
            .accept()
            .await
            .expect("FIX server failed to accept connection");
        let telemetry = telemetry.clone();

        tokio::spawn(async move {
            if let Err(error) = handle_connection(stream, telemetry).await {
                eprintln!("FIX connection failed: {error}");
            }
        });
    }
}

async fn handle_connection(stream: TcpStream, telemetry: Telemetry) -> io::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut request = Vec::new();
    reader.read_until(b'\n', &mut request).await?;

    let started = std::time::Instant::now();
    let workload_result = match workload_fields(&request) {
        Ok(Some(workload)) => crate::workload::run(workload, &telemetry).await,
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    if let Err(error) = &workload_result {
        tracing::error!("FIX workload failed: {error}");
    }
    let success = workload_result.is_ok() && is_heartbeat(&request);
    let response = if workload_result.is_err() {
        build_message(b"35=3\x0158=Invalid or failed workload\x01")
    } else if success {
        heartbeat_message()
    } else {
        reject_message()
    };

    writer.write_all(&response).await?;
    telemetry.record(
        "fix",
        success,
        started.elapsed(),
        request.len() as u64,
        response.len() as u64,
    );
    Ok(())
}

fn workload_fields(
    message: &[u8],
) -> Result<Option<crate::workload::WorkloadRequest>, crate::workload::RequestError> {
    let mut cpu = None;
    let mut duration = None;
    let mut affinity = None;
    for field in message.split(|byte| *byte == 1 || *byte == b'\n') {
        if let Some(value) = field.strip_prefix(b"9000=") {
            cpu = Some(std::str::from_utf8(value).map_err(|_| {
                crate::workload::RequestError::Invalid("invalid FIX CPU value".into())
            })?);
        } else if let Some(value) = field.strip_prefix(b"9001=") {
            duration = Some(std::str::from_utf8(value).map_err(|_| {
                crate::workload::RequestError::Invalid("invalid FIX duration".into())
            })?);
        } else if let Some(value) = field.strip_prefix(b"9002=") {
            affinity = Some(std::str::from_utf8(value).map_err(|_| {
                crate::workload::RequestError::Invalid("invalid FIX affinity".into())
            })?);
        }
    }
    crate::workload::from_values(cpu, duration, affinity)
}

fn is_heartbeat(message: &[u8]) -> bool {
    message
        .split(|byte| *byte == 1 || *byte == b'\n')
        .any(|field| field == b"35=0")
}

fn heartbeat_message() -> Vec<u8> {
    build_message(b"35=0\x01")
}

fn reject_message() -> Vec<u8> {
    build_message(b"35=3\x0158=Unsupported FIX message\x01")
}

fn build_message(body: &[u8]) -> Vec<u8> {
    let mut message = format!("8=FIX.4.4\x019={}\x01", body.len()).into_bytes();
    message.extend_from_slice(body);
    let checksum = message.iter().map(|byte| *byte as u32).sum::<u32>() % 256;
    message.extend_from_slice(format!("10={checksum:03}\x01\n").as_bytes());
    message
}
