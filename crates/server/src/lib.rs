//! See README.md for this crate's contract.
#![expect(
    non_snake_case,
    reason = "a field of a row or a reply is named as its column and JSON key are"
)]

pub mod app;
pub mod auth;
pub mod config;
pub mod db;
pub mod http;
pub mod jobs;
pub mod js;
mod js_date;
pub mod ready;
pub mod release;
pub mod routes;
pub mod schema;
pub mod serve;
pub mod services;
#[cfg(test)]
mod types;
pub mod zod;
