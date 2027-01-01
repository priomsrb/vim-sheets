//! What a browser page provides to the engine: the time, chance, and a JavaScript interpreter.

use crate::value::{err, Res, Value};
use serde_json::{json, Value as Json};

mod page {
    #[link(wasm_import_module = "host")]
    extern "C" {
        pub fn now() -> f64;
        pub fn unix_now() -> f64;
        pub fn random() -> f64;
        pub fn script(ptr: *const u8, len: usize) -> *mut u8;
    }
}

/// Days since 1970 in local time.
pub fn now() -> f64 {
    // SAFETY: the page provides these, and they take no pointers.
    unsafe { page::now() }
}
pub fn unix_now() -> u64 {
    unsafe { page::unix_now() as u64 }
}
pub fn random() -> f64 {
    unsafe { page::random() }
}

/// Memory for a text that the page passes in. It is freed by [`take`].
pub fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}
/// # Safety
/// `ptr` must come from [`alloc`] with the same length, and not be used again.
pub unsafe fn take(ptr: *mut u8, len: usize) -> Vec<u8> {
    Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)).into_vec()
}

fn script(request: Json) -> Result<Json, String> {
    let text = request.to_string();
    // SAFETY: the page answers with memory from `alloc` that starts with the length of the text.
    let reply = unsafe {
        let p = page::script(text.as_ptr(), text.len());
        let n = u32::from_le_bytes(*p.cast::<[u8; 4]>()) as usize;
        take(p, n + 4)
    };
    let mut reply: Json = serde_json::from_slice(&reply[4..]).map_err(|e| e.to_string())?;
    match reply["error"].take() {
        Json::String(e) => Err(e),
        _ => Ok(reply["value"].take()),
    }
}

pub fn check(source: &str) -> Result<(), String> {
    script(json!({ "source": source })).map(|_| ())
}

pub fn call(source: &str, args: &[Value]) -> Res {
    let args: Vec<Json> = args.iter().map(to_json).collect();
    let out = script(json!({ "source": source, "args": args })).and_then(from_json);
    out.or_else(|e| err("#JS!", e))
}

fn to_json(v: &Value) -> Json {
    match v {
        Value::Empty => Json::Null,
        Value::Num(n, u) if u.is_percent() => json!(n / 100.0),
        Value::Num(n, _) => json!(n),
        Value::Text(s) => json!(s),
        Value::Bool(b) => json!(b),
        Value::Date(d) => {
            let (y, m, day) = crate::date::civil(*d);
            json!({ "date": [y, m - 1, day, 0, 0, (d.fract() * 86400.0).round()] })
        }
        Value::Err(e) => json!(e.code),
        Value::Arr(rows) => rows.iter().map(|r| r.iter().map(to_json).collect::<Json>()).collect(),
    }
}

fn from_json(v: Json) -> Result<Value, String> {
    Ok(match v {
        Json::Null => Value::Empty,
        Json::Bool(b) => Value::Bool(b),
        Json::Number(n) => Value::num(n.as_f64().unwrap_or(0.0)),
        Json::String(s) => Value::Text(s),
        v => {
            let part = |i: usize| v["date"][i].as_i64().unwrap_or(0);
            let day = crate::date::serial(part(0), part(1) + 1, part(2)).ok_or("The script returned a date out of range")?;
            Value::Date(day + (part(3) * 3600 + part(4) * 60 + part(5)) as f64 / 86400.0)
        }
    })
}
