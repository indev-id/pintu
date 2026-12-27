//! Questions in a terminal.

use anyhow::{bail, Result};
use std::io::{BufRead, IsTerminal, Write};

pub fn line(question: &str, default: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        bail!("missing an answer: {question}");
    }
    eprint!("{question}{}: ", if default.is_empty() { String::new() } else { format!(" [{default}]") });
    std::io::stderr().flush()?;
    let mut s = String::new();
    std::io::stdin().lock().read_line(&mut s)?;
    let s = s.trim();
    Ok(if s.is_empty() { default.to_string() } else { s.to_string() })
}

/// For what is nearly always the default: a script doesn't have to say it.
#[cfg(feature = "agent")]
pub fn usual(question: &str, default: &str) -> Result<String> {
    if std::io::stdin().is_terminal() { line(question, default) } else { Ok(default.to_string()) }
}

/// A script that doesn't say it gets the careful answer: no.
#[cfg(feature = "agent")]
pub fn yes(question: &str) -> Result<bool> {
    Ok(std::io::stdin().is_terminal() && matches!(line(question, "yes")?.to_ascii_lowercase().as_str(), "y" | "yes" | "ya"))
}

/// Not shown while typing. A script can give it on standard input.
#[cfg(feature = "agent")]
pub fn secret(question: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        let mut s = String::new();
        std::io::stdin().lock().read_line(&mut s)?;
        if s.trim().is_empty() {
            bail!("missing an answer: {question}");
        }
        return Ok(s.trim().to_string());
    }
    Ok(rpassword::prompt_password(format!("{question}: "))?.trim().to_string())
}
