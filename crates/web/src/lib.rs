//! The engine for web pages. Requests and replies are JSON texts; web/src/engine.js is the other side.
#![cfg(target_arch = "wasm32")]

use qcalc_engine::book::{Edit, Rect};
use qcalc_engine::command;
use qcalc_engine::host;
use qcalc_engine::screen::{self, Screen};
use qcalc_engine::{agent, clip, complete, rates, Book};
use serde::Deserialize;
use serde_json::{json, Value};
use std::cell::RefCell;

const YOU: &str = "you";
const AI: &str = "ai";

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", rename_all_fields = "camelCase")]
enum Request {
    Open { entries: Vec<(String, String)>, date_format: String },
    /// Entries to save since the last call.
    Changes,
    Sync { tab: Option<i64>, full: bool },
    Edit { label: String, edits: Vec<Edit> },
    Exec { tab: i64, line: String },
    Peek { tab: i64, text: String },
    Complete { tab: i64, before: String },
    Copy { tab: i64, rect: Rect, rows: bool, plain: bool },
    Contents { html: String, text: String },
    Log { tab: i64, source: String, input: String, output: String, ok: bool },
    Rates { body: Value },
    RatesDue,
    Export,
    Import { text: String },
    /// The AI's instructions, its tools, and the request with what the user is looking at.
    Ask { tab: i64, rect: Rect, request: String },
    Tool { tab: i64, group: String, name: String, input: Value },
}

#[derive(Default)]
struct State {
    book: Option<Book>,
    screen: Screen,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn answer(state: &mut State, request: Request) -> Result<Value, String> {
    if let Request::Open { entries, date_format } = request {
        state.book = Some(Book::from_entries(entries, &date_format)?);
        return Ok(Value::Null);
    }
    let book = state.book.as_mut().ok_or("The workbook is not open")?;
    Ok(match request {
        Request::Open { .. } => unreachable!(),
        Request::Changes => json!(book.take_changes()),
        Request::Sync { tab, full } => json!(state.screen.sync(book, tab, full)?),
        Request::Edit { label, edits } => json!(book.edit_all(YOU, &label, edits)?),
        Request::Exec { tab, line } => json!(command::run(book, tab, YOU, &line)),
        Request::Peek { tab, text } => json!(screen::peek(book, tab, &text)),
        Request::Complete { tab, before } => json!(complete::complete(book, tab, &before)),
        Request::Copy { tab, rect, rows, plain } => json!(clip::build(book, tab, rect, rows, plain)),
        Request::Contents { html, text } => json!(clip::contents(html, text)),
        Request::Log { tab, source, input, output, ok } => json!(book.log_console(tab, &source, &input, &output, ok)?),
        Request::Rates { body } => json!(book.store_rates(&rates::read(&body)?)?),
        Request::RatesDue => json!(book.rates_due()),
        Request::Export => json!(book.export()),
        Request::Import { text } => json!(book.import(YOU, &text)?),
        Request::Ask { tab, rect, request } => json!({
            "system": agent::SYSTEM,
            "help": command::HELP,
            "tools": agent::tools(),
            "prompt": agent::prompt(book, tab, rect, &request),
        }),
        Request::Tool { tab, group, name, input } => {
            book.group = Some(group);
            let result = agent::call(book, AI, Some(tab), &name, &input, &mut |b, t, l| {
                let reply = command::run(b, t, AI, l);
                if !command::is_read_only(l) && !l.eq_ignore_ascii_case("cls") {
                    let _ = b.log_console(t, AI, l, &reply.output, reply.ok);
                }
                reply
            });
            book.group = None;
            json!(result?)
        }
    })
}

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    host::alloc(len)
}

/// # Safety
/// The text must be in memory from `alloc`, which this frees.
#[no_mangle]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    drop(host::take(ptr, len));
}

/// Takes a request and returns the reply, which starts with its length. The page frees it.
/// # Safety
/// The request must be in memory from `alloc`, which this frees.
#[no_mangle]
pub unsafe extern "C" fn call(ptr: *mut u8, len: usize) -> *mut u8 {
    let request = host::take(ptr, len);
    let result = serde_json::from_slice(&request)
        .map_err(|e| e.to_string())
        .and_then(|r| STATE.with(|s| answer(&mut s.borrow_mut(), r)));
    let reply = match result {
        Ok(v) => json!({ "value": v }),
        Err(e) => json!({ "error": e }),
    }
    .to_string();
    let p = host::alloc(reply.len() + 4);
    std::ptr::copy_nonoverlapping((reply.len() as u32).to_le_bytes().as_ptr(), p, 4);
    std::ptr::copy_nonoverlapping(reply.as_ptr(), p.add(4), reply.len());
    p
}
