//! Replays one corpus against two servers and reports every difference. `README.md` is the
//! contract.
pub mod auth;
pub mod canon;
pub mod compare;
pub mod corpus;
mod dice;
pub mod fuzz;
pub mod http;
pub mod ledger;
mod mutate;
pub mod order;
pub mod pgproxy;
pub mod plant;
pub mod pooler;
pub mod postgres;
pub mod recorder;
pub mod rows;
pub mod run;
pub mod school;
pub mod scratch;
pub mod server;
pub mod snapshot;
pub mod traffic;
pub mod world;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
