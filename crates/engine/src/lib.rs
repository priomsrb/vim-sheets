//! The calculation engine behind Quick Calc, shared by the app and the command line tool.

pub mod book;
pub mod command;
pub mod complete;
pub mod date;
pub mod eval;
pub mod functions;
pub mod js;
pub mod parser;
pub mod rates;
pub mod units;
pub mod value;

pub use book::Book;
