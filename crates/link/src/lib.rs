//! The side of a link that accepts nodes (ADR 0023, ADR 0025). `fronde-central` and a node that
//! other nodes link to use it: [`pairing`] makes and checks the codes and the node tokens,
//! [`registry`] holds the nodes connected now, and [`relay`] sends a browser's requests to one of
//! them. The database tables, the pages and the sign-in belong to each user of this crate.

pub mod pairing;
pub mod registry;
pub mod relay;
