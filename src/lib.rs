//! Tatu — the animal that carries its house on its back.
//!
//! A Rust CLI that makes every new machine home: idempotent, declarative
//! setup replication for Claude Code / Cursor.

pub mod access;
pub mod coverage;
pub mod exec;
pub mod flags;
pub mod fsutil;
pub mod init;
pub mod journal;
pub mod manifest;
pub mod plan;
pub mod provider;
pub mod providers;
pub mod report;
pub mod secrets;
pub mod submit;
