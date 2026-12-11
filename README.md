# Multiprotocol Server

## Overview
The Multiprotocol Server is designed to handle multiple communication protocols, with an initial implementation of the FIX protocol using asynchronous Rust. This server can accept TCP connections, process incoming messages, and respond appropriately based on the message type.

## Technology history

The dates below mark a notable origin or public standardization milestone; they
are not directly comparable measures of when each technology was first
conceived. Webhooks and WebRTC are included for context, but are proposed
features rather than current implementations in this project.

| Technology | Development milestone |
| --- | --- |
| FIX | Initiated in 1992 by Fidelity Investments and Salomon Brothers ([history](https://en.wikipedia.org/wiki/Financial_Information_Exchange); [FIX Trading Community](https://fixtrading.org/standards/fix-protocol/)) |
| REST | First developed from October 1994 to August 1995 while shaping HTTP; formalized in Fielding's 2000 dissertation ([history](https://roy.gbiv.com/pubs/dissertation/evaluation.htm); [dissertation](https://ics.uci.edu/~fielding/pubs/dissertation/top.htm)) |
| SOAP | An Internet-Draft was published in September 1999; SOAP 1.1 followed as a W3C Note in May 2000 ([draft](https://datatracker.ietf.org/doc/html/draft-box-http-soap-00); [history](https://www.w3.org/standards/history/SOAP/)) |
| Webhooks | Jeff Lindsay described web hooks as HTTP POST callbacks in May 2007 ([article](https://progrium.github.io/blog/2007/05/03/web-hooks-to-revolutionize-the-web/)) |
| WebSocket | Standardized as IETF RFC 6455 in December 2011 ([RFC](https://www.rfc-editor.org/rfc/rfc6455)) |
| WebRTC | Standardization work began in 2011; WebRTC 1.0 became a W3C Recommendation on January 26, 2021 ([specification](https://www.w3.org/TR/2021/REC-webrtc-20210126/)) |
| GraphQL | Created at Facebook in 2012; open-sourcing began in 2015 ([source](https://engineering.fb.com/2015/09/14/core-infra/graphql-a-data-query-language/)) |
| gRPC | Announced and open-sourced by Google in February 2015 ([announcement](https://opensource.googleblog.com/2015/02/introducing-grpc-new-open-source-http2.html)) |

## Rust Implementation
The Rust implementation is located in the `Rust/src/protocols/fix/mod.rs` file. It includes the following main functions:
- `serve`: Binds to a specified address and listens for incoming TCP connections.
- `handle_connection`: Manages the communication with a connected client, processing messages and sending responses.
- `is_heartbeat`: Checks if the incoming message is a heartbeat message.
- `heartbeat_message`: Constructs a response for a heartbeat message.
- `reject_message`: Constructs a response for unsupported messages.
- `build_message`: Builds a complete FIX message including a checksum.

## Setup
To set up the Rust server, ensure you have Rust and Cargo installed. Clone the repository and navigate to the `Rust` directory. Use the following command to run the server:

```bash
cargo run
```

## Usage
Once the server is running, it will listen for incoming FIX protocol messages. Clients can connect to the server and send messages according to the FIX protocol specifications. The server will respond to heartbeat messages and reject unsupported messages.

## Performance comparisons
See the [benchmark results and reproduction guide](Rust/benchmarks/README.md).

## Project history

The original `bdd-rust-multiprotocol-server` main branch and its Git history
were imported into this repository; the current Rust project is in `Rust/`.
Its six merged pull requests, descriptions, comments, and reviews are
preserved in the [GitHub API archive](history/bdd-rust-pull-requests.json).

Two unfinished experiments are preserved without merging them into the
current server: `archive/bdd-rust/console-activity` and
`archive/bdd-rust/web-protocol-sync-workload`. These are historical source
branches with the Rust project at the repository root, not branches based on
the current `Rust/` layout. They require review and adaptation before use.

## JavaScript REST client

See the [JavaScript REST client instructions](Rust/README.md#javascript-rest-client) to exercise the Rust server's HTTP endpoints using Node.js.

## Contributing
Contributions are welcome! Please feel free to submit issues or pull requests for enhancements or bug fixes.