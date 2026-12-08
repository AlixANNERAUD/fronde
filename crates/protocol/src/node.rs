//! What a node and `fronde-central` exchange (ADR 0023). A node pairs once with
//! `POST /node/pair`, then holds a WebSocket open to `GET /node/ws`. The binary messages of
//! that WebSocket carry one HTTP/2 connection, on which the central is the client and the node
//! the server.

use serde::{Deserialize, Serialize};

/// The version of this protocol. The central refuses a node with another one.
pub const NODE_PROTOCOL: u32 = 1;

/// The header of `GET /node/ws` that holds the node's [`NODE_PROTOCOL`].
pub const NODE_PROTOCOL_HEADER: &str = "fronde-node-protocol";

/// Where a node pairs.
pub const PAIR_PATH: &str = "/node/pair";

/// Where a node connects.
pub const CONNECT_PATH: &str = "/node/ws";

/// The body of `POST /node/pair`, as JSON.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRequest {
    /// The one-time code the central showed, with or without its dashes.
    pub code: String,
    /// The node's identifier: a UUID that the node makes once and keeps.
    pub node_id: String,
    /// The name the central shows for the node, such as the machine's host name.
    pub name: String,
    /// The node's operating system, such as `linux`.
    pub platform: String,
}

/// The answer to a [`PairRequest`] that the central accepted, as JSON. The token is the node's
/// bearer token for `GET /node/ws`. The central keeps only its digest. No `Debug`: the
/// token must not reach a log.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairResponse {
    pub token: String,
}
