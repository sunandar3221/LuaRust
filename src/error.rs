use std::fmt;

/// Error with an optional location in a `.luars` or `.rs` source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaRustError {
    pub message: String,
    /// 1-based line.
    pub line: Option<usize>,
    /// 1-based column (in characters).
    pub col: Option<usize>,
    /// Length of the highlighted span, in characters.
    pub len: usize,
    pub help: Option<String>,
}

impl LuaRustError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: None,
            col: None,
            len: 1,
            help: None,
        }
    }

    pub fn at(message: impl Into<String>, line: usize, col: usize, len: usize) -> Self {
        Self {
            message: message.into(),
            line: Some(line),
            col: Some(col),
            len: len.max(1),
            help: None,
        }
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn at_span(mut self, line: usize, col: usize, len: usize) -> Self {
        self.line = Some(line);
        self.col = Some(col);
        self.len = len.max(1);
        self
    }

    /// Render a compact, rustc-style diagnostic against `source`.
    pub fn render(&self, source: &str, filename: &str) -> String {
        let mut out = format!("error: {}\n", self.message);
        if let (Some(line), Some(col)) = (self.line, self.col) {
            out.push_str(&format!(" --> {}:{}:{}\n", filename, line, col));
            if let Some(text) = source.lines().nth(line.saturating_sub(1)) {
                let width = line.to_string().len().max(1);
                let shown: String = text.chars().take(160).collect();
                let line_len = text.chars().count();
                let pad = width + 1;
                out.push_str(&format!("{} |\n", " ".repeat(pad)));
                out.push_str(&format!("{} | {}\n", line, shown));
                let caret_col = col.saturating_sub(1).min(line_len);
                let caret_len = self
                    .len
                    .min(line_len.saturating_sub(caret_col))
                    .max(1);
                out.push_str(&format!(
                    "{} | {}{}\n",
                    " ".repeat(pad),
                    " ".repeat(caret_col),
                    "^".repeat(caret_len)
                ));
            }
        }
        if let Some(help) = &self.help {
            out.push_str(&format!("help: {}\n", help));
        }
        out
    }
}

impl fmt::Display for LuaRustError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let (Some(line), Some(col)) = (self.line, self.col) {
            write!(f, " (baris {}, kolom {})", line, col)?;
        }
        if let Some(help) = &self.help {
            write!(f, " — {}", help)?;
        }
        Ok(())
    }
}

impl std::error::Error for LuaRustError {}

pub type Result<T> = std::result::Result<T, LuaRustError>;
