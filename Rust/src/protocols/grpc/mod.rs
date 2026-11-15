use std::net::SocketAddr;
use tonic::{Request, Response, Status};

use crate::{hello, protocols::protocol_response, telemetry::Telemetry};

pub(crate) async fn serve(addr: SocketAddr, telemetry: Telemetry) {
    tonic::transport::Server::builder()
        .add_service(hello::hello_server::HelloServer::new(GrpcHello {
            telemetry,
        }))
        .serve(addr)
        .await
        .expect("gRPC server failed");
}

struct GrpcHello {
    telemetry: Telemetry,
}

#[tonic::async_trait]
impl hello::hello_server::Hello for GrpcHello {
    async fn say_hello(
        &self,
        request: Request<hello::HelloRequest>,
    ) -> Result<Response<hello::HelloReply>, Status> {
        let started = std::time::Instant::now();
        let metadata = request.metadata();
        let get = |name| {
            metadata
                .get(name)
                .map(|value| {
                    value
                        .to_str()
                        .map_err(|_| format!("invalid {name} metadata"))
                })
                .transpose()
        };
        let workload = crate::workload::from_values(
            get("x-workload-cpu-percent").map_err(Status::invalid_argument)?,
            get("x-workload-duration-ms").map_err(Status::invalid_argument)?,
            get(crate::workload::AFFINITY_HEADER).map_err(Status::invalid_argument)?,
        )
        .map_err(|error| Status::invalid_argument(error.to_string()))?;
        if let Some(workload) = workload {
            crate::workload::run(workload, &self.telemetry)
                .await
                .map_err(|error| Status::internal(error.to_string()))?;
        }
        let request = request.into_inner();
        let response_message = protocol_response("gRPC");
        self.telemetry.record(
            "grpc",
            true,
            started.elapsed(),
            (request.name.len() + request.payload.len()) as u64,
            response_message.len() as u64,
        );
        Ok(Response::new(hello::HelloReply {
            message: response_message,
        }))
    }
}
