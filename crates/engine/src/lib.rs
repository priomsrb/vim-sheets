//! The calculation engine behind Quick Calc, shared by the app, the command line tool and the web version.

pub mod agent;
pub mod book;
pub mod clip;
pub mod command;
pub mod complete;
pub mod date;
pub mod eval;
pub mod functions;
#[cfg(target_arch = "wasm32")]
pub mod host;
pub mod js;
pub mod parser;
#[cfg(not(target_arch = "wasm32"))]
mod quickjs;
pub mod rates;
pub mod screen;
#[cfg(not(target_arch = "wasm32"))]
mod sqlite;
mod store;
pub mod units;
pub mod value;

pub use book::Book;
