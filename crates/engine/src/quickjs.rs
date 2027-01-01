//! Runs JavaScript in an embedded QuickJS engine.

use crate::value::{err, Res, Value};
use rquickjs::{function::Args, Array, CatchResultExt, Context, Ctx, Function, Runtime, Value as Js};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const TIME_LIMIT: Duration = Duration::from_millis(250);
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

struct Engine {
    context: Context,
    deadline: Rc<Cell<Instant>>,
    _runtime: Runtime,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

fn start() -> Result<Engine, rquickjs::Error> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    runtime.set_max_stack_size(512 * 1024);
    let deadline = Rc::new(Cell::new(Instant::now()));
    let d = deadline.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > d.get())));
    let context = Context::full(&runtime)?;
    Ok(Engine { context, deadline, _runtime: runtime })
}

pub fn call(source: &str, args: &[Value]) -> Res {
    ENGINE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            match start() {
                Ok(e) => *slot = Some(e),
                Err(e) => return err("#JS!", format!("JavaScript could not start: {e}")),
            }
        }
        let engine = slot.as_ref().unwrap();
        engine.deadline.set(Instant::now() + TIME_LIMIT);
        let result = engine.context.with(|ctx| run(&ctx, source, args));
        let timed_out = Instant::now() > engine.deadline.get();
        if result.is_err() {
            // A stopped script may leave its memory in use; begin again with a clean engine.
            *slot = None;
        }
        match result {
            Err(_) if timed_out => err("#JS!", "The script took longer than 250 ms and was stopped"),
            Err(msg) => err("#JS!", msg),
            Ok(v) => Ok(v),
        }
    })
}

pub fn check(source: &str) -> Result<(), String> {
    let engine = start().map_err(|e| e.to_string())?;
    engine.deadline.set(Instant::now() + TIME_LIMIT);
    engine.context.with(|ctx| {
        ctx.eval::<Js, _>(source).catch(&ctx).map(|_| ()).map_err(|e| message(&e.to_string()))
    })
}

fn message(e: &str) -> String {
    e.lines().next().unwrap_or("Script error").trim().to_string()
}

fn run<'js>(ctx: &Ctx<'js>, source: &str, args: &[Value]) -> Result<Value, String> {
    let f: Function = ctx.eval(source).catch(ctx).map_err(|e| message(&e.to_string()))?;
    let mut list = Args::new(ctx.clone(), args.len());
    for a in args {
        list.push_arg(to_js(ctx, a).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    }
    let out: Js = f.call_arg(list).catch(ctx).map_err(|e| message(&e.to_string()))?;
    from_js(out)
}

fn to_js<'js>(ctx: &Ctx<'js>, v: &Value) -> rquickjs::Result<Js<'js>> {
    use rquickjs::IntoJs;
    match v {
        Value::Empty => Ok(Js::new_null(ctx.clone())),
        Value::Num(n, u) if u.is_percent() => (n / 100.0).into_js(ctx),
        Value::Num(n, _) => n.into_js(ctx),
        Value::Text(s) => s.as_str().into_js(ctx),
        Value::Bool(b) => b.into_js(ctx),
        Value::Date(d) => {
            // A real Date at local midnight, so getDate() and friends give the calendar day.
            let (y, m, day) = crate::date::civil(*d);
            let secs = (d.fract() * 86400.0).round();
            ctx.eval(format!("new Date({y},{},{day},0,0,{secs})", m - 1))
        }
        Value::Err(e) => e.code.into_js(ctx),
        Value::Arr(rows) => {
            let out = Array::new(ctx.clone())?;
            for (i, row) in rows.iter().enumerate() {
                let line = Array::new(ctx.clone())?;
                for (j, v) in row.iter().enumerate() {
                    line.set(j, to_js(ctx, v)?)?;
                }
                out.set(i, line)?;
            }
            out.into_js(ctx)
        }
    }
}

fn from_js(v: Js<'_>) -> Result<Value, String> {
    if v.is_null() || v.is_undefined() {
        return Ok(Value::Empty);
    }
    if let Some(b) = v.as_bool() {
        return Ok(Value::Bool(b));
    }
    if let Some(n) = v.as_number() {
        return if n.is_finite() { Ok(Value::num(n)) } else { Err(format!("The script returned {n}")) };
    }
    if let Some(s) = v.as_string() {
        return s.to_string().map(Value::Text).map_err(|e| e.to_string());
    }
    if let Some(o) = v.as_object() {
        if o.get::<_, Js>("getFullYear").is_ok_and(|f| f.is_function()) {
            let part = |name: &str| -> Result<i64, String> {
                let f: Function = o.get(name).map_err(|e| e.to_string())?;
                let n: f64 = f.call((rquickjs::function::This(o.clone()),)).map_err(|e| e.to_string())?;
                if n.is_nan() { Err("The script returned an invalid date".into()) } else { Ok(n as i64) }
            };
            let secs = part("getHours")? * 3600 + part("getMinutes")? * 60 + part("getSeconds")?;
            return crate::date::serial(part("getFullYear")?, part("getMonth")? + 1, part("getDate")?)
                .map(|d| Value::Date(d + secs as f64 / 86400.0))
                .ok_or_else(|| "The script returned a date out of range".into());
        }
    }
    Err("The script must return a number, text, true/false or a date".into())
}
