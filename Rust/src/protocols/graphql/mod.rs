use async_graphql::{EmptyMutation, EmptySubscription, Object, Schema};
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::{
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
};

use crate::{protocols::protocol_response, AppState};

pub(crate) type AppSchema = Schema<QueryRoot, EmptyMutation, EmptySubscription>;

pub(crate) fn schema() -> AppSchema {
    Schema::build(QueryRoot, EmptyMutation, EmptySubscription).finish()
}

pub(crate) struct QueryRoot;

#[Object]
impl QueryRoot {
    async fn hello(&self, _payload: Option<String>) -> String {
        protocol_response("GraphQL")
    }
}

pub(crate) async fn handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: GraphQLRequest,
) -> Response {
    let started = std::time::Instant::now();
    if let Err(error) = crate::workload::run_from_headers(&headers, &state.telemetry).await {
        return (error.http_status(), error.to_string()).into_response();
    }
    let request = request.into_inner().data(started);
    let request_bytes = request.query.len() as u64;
    let response = state.schema.execute(request).await;
    let response_bytes = serde_json::to_vec(&response).map_or(0, |body| body.len() as u64);
    state.telemetry.record(
        "graphql",
        response.errors.is_empty(),
        started.elapsed(),
        request_bytes,
        response_bytes,
    );
    GraphQLResponse::from(response).into_response()
}
