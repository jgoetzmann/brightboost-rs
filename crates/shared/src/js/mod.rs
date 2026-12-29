//! The parts of JavaScript the TypeScript code leans on without saying so: how numbers print and round, how
//! JSON is read and written, what a string's length is.
pub mod json;
pub mod number;
pub mod string;

pub use json::{ParseError, Value};
pub use string::JsString;
