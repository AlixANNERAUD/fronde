//! Database entities of Fronde, generated with `sea-orm-cli` from the migrated schema by
//! `mise run entities`. Do not edit the files in `entities/` and `central/` by hand.

pub mod entities;

/// The entities of `central.db`, the database of `fronde-central`.
pub mod central;

pub use entities::*;
