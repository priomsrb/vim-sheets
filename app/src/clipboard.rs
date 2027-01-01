//! Reads and writes the system clipboard.

use arboard::Clipboard;
use qcalc_engine::clip::{self, Contents, Data};

/// Clipboard managers and remote desktops hold the clipboard for a moment after each change,
/// so try again for a short while before giving up.
fn patiently<T>(mut f: impl FnMut(&mut Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let mut tries = 0;
    loop {
        match Clipboard::new().and_then(|mut c| f(&mut c)) {
            Ok(v) => return Ok(v),
            Err(e) if tries == 15 => return Err(format!("The clipboard is not available: {e}")),
            Err(_) => tries += 1,
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

/// Nothing of the wanted kind on the clipboard is an empty result, not an error. Only a busy
/// clipboard is worth another try; for missing HTML, Windows gives an error of no set kind.
fn optional(r: Result<String, arboard::Error>) -> Result<String, arboard::Error> {
    match r {
        Err(arboard::Error::ClipboardOccupied) => r,
        r => Ok(r.unwrap_or_default()),
    }
}

pub fn write(d: Data) -> Result<(), String> {
    patiently(|c| c.set().html(d.html.as_str(), Some(d.text.as_str())))
}

pub fn read() -> Result<Contents, String> {
    let html = patiently(|c| optional(c.get().html()))?;
    let text = patiently(|c| optional(c.get_text()))?;
    Ok(clip::contents(html, text))
}
