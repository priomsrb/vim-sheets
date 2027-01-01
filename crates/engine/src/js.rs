//! JavaScript formulas.
//!
//! They run in QuickJS, an interpreter that gives scripts no file, network, page or timer access,
//! and are stopped when they use too much time or memory. A browser loads its own copy of QuickJS.

#[cfg(target_arch = "wasm32")]
use crate::host as engine;
#[cfg(not(target_arch = "wasm32"))]
use crate::quickjs as engine;
use crate::value::{Res, Value};

/// Calls a function with the given parameter names and body.
/// The body may be a single expression or a `{ ... }` block that returns a value.
pub fn call(params: &str, body: &str, args: &[Value]) -> Res {
    for a in args {
        if let Value::Err(e) = a {
            return Err(e.clone());
        }
    }
    engine::call(&source(params, body), args)
}

/// Checks that a definition is valid JavaScript without running it.
pub fn check(params: &str, body: &str) -> Result<(), String> {
    engine::check(&source(params, body))
}

fn source(params: &str, body: &str) -> String {
    let body = body.trim();
    if body.starts_with('{') {
        format!("(function({params}){{\"use strict\";\n{}\n}})", body.trim_start_matches('{').trim_end().strip_suffix('}').unwrap_or(""))
    } else {
        format!("(function({params}){{\"use strict\"; return (\n{body}\n);}})")
    }
}
