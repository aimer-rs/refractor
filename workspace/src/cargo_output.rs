//! Read-only terminal buffer for integrated Cargo commands (such as `cargo check` via
//! `rust-analyzer`'s flycheck), backed by `saltty::terminal::Terminal` so output renders with
//! full ANSI colors, scrollback, text selection, and clickable `path:line:col` links.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use refractor_lsp::{ProjectProblem, Weight};
use saltty::terminal::Terminal;

/// Read-only terminal buffer holding ANSI-styled output from an integrated Cargo command.
///
/// Cloning shares the underlying terminal grid and generation counter cheaply.
#[derive(Clone)]
pub struct CargoOutput {
    terminal: Arc<Mutex<Terminal>>,
    generation: Arc<AtomicU64>,
    title: String,
    running: bool,
    last_progress: Option<String>,
}

impl Default for CargoOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl CargoOutput {
    const DEFAULT_ROWS: usize = 16;
    const DEFAULT_COLS: usize = 120;

    /// Creates an empty read-only output buffer.
    pub fn new() -> Self {
        Self {
            terminal: Arc::new(Mutex::new(Terminal::new(
                Self::DEFAULT_ROWS,
                Self::DEFAULT_COLS,
            ))),
            generation: Arc::new(AtomicU64::new(1)),
            title: "cargo check".to_owned(),
            running: false,
            last_progress: None,
        }
    }

    /// Resets the buffer for a fresh command run while preserving the current terminal dimensions.
    pub fn clear(&mut self, title: impl Into<String>) {
        self.title = title.into();
        self.running = true;
        self.last_progress = None;
        if let Ok(mut term) = self.terminal.lock() {
            let rows = term.rows().max(1);
            let cols = term.cols().max(1);
            *term = Terminal::new(rows, cols);
        }
        self.bump_and_redraw();
    }

    /// Feeds ANSI-styled text into the buffer, normalizing bare `\n` to `\r\n`, and scrolls to the bottom.
    pub fn write_ansi(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut normalized = String::with_capacity(text.len() + 16);
        let mut prev_cr = false;
        for ch in text.chars() {
            if ch == '\n' && !prev_cr {
                normalized.push('\r');
            }
            normalized.push(ch);
            prev_cr = ch == '\r';
        }
        if let Ok(mut term) = self.terminal.lock() {
            term.feed(normalized.as_bytes());
            term.reset_viewport();
        }
        self.bump_and_redraw();
    }

    /// Appends a single ANSI-styled line followed by a newline.
    pub fn write_line(&self, line: &str) {
        let mut full = String::with_capacity(line.len() + 2);
        full.push_str(line);
        full.push_str("\r\n");
        self.write_ansi(&full);
    }

    /// Appends a progress line if it differs from the most recent progress line.
    pub fn write_progress(&mut self, line: &str) {
        if self.last_progress.as_deref() == Some(line) {
            return;
        }
        self.last_progress = Some(line.to_owned());
        self.write_line(line);
    }

    /// Reads the underlying terminal grid under its lock.
    pub fn with_terminal<R>(&self, f: impl FnOnce(&Terminal) -> R) -> R {
        let term = self
            .terminal
            .lock()
            .expect("cargo output terminal lock poisoned");
        f(&term)
    }

    /// Mutates the underlying terminal grid (e.g. viewport scroll) under its lock.
    pub fn with_terminal_mut<R>(&self, f: impl FnOnce(&mut Terminal) -> R) -> R {
        let mut term = self
            .terminal
            .lock()
            .expect("cargo output terminal lock poisoned");
        f(&mut term)
    }

    /// Resizes the terminal grid when the panel viewport dimensions change.
    pub fn resize(&self, rows: usize, cols: usize) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let changed = {
            let mut term = self
                .terminal
                .lock()
                .expect("cargo output terminal lock poisoned");
            if term.rows() == rows && term.cols() == cols {
                false
            } else {
                term.resize(rows, cols);
                true
            }
        };
        if changed {
            self.bump_and_redraw();
        }
    }

    /// Monotonic counter incremented whenever the buffer content or viewport changes.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Marks the viewport dirty (e.g. after scrolling) without modifying text.
    pub fn mark_dirty(&self) {
        self.bump_and_redraw();
    }

    /// Display title shown in the Cargo output panel tab (e.g. `"cargo check"`).
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Whether a command is currently in progress.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Updates whether the command is currently running.
    pub fn set_running(&mut self, running: bool) {
        self.running = running;
        self.bump_and_redraw();
    }

    fn bump_and_redraw(&self) {
        self.generation.fetch_add(1, Ordering::Release);
        aimer::events::window::request_animation_frame();
    }
}

/// Formats a single [`ProjectProblem`] as ANSI-colored rustc-style output.
///
/// Uses `problem.rendered` (from `rust-analyzer`'s `data.rendered`) when available, adding subtle
/// ANSI color accents if the server sent plain text. Falls back to a concise `error/warning` +
/// `--> path:line:col` block when `rendered` is absent.
pub fn format_diagnostic_ansi(problem: &ProjectProblem, workspace_root: &Path) -> String {
    if let Some(rendered) = problem
        .rendered
        .as_deref()
        .map(str::trim_end)
        .filter(|s| !s.is_empty())
    {
        if rendered.contains('\x1b') {
            return format!("{rendered}\n\n");
        }
        return colorize_rendered_diagnostic(rendered);
    }

    let (label, color) = match problem.weight {
        Weight::Error => ("error", "\x1b[1;31m"),
        Weight::Warning => ("warning", "\x1b[1;33m"),
        Weight::Weak => ("note", "\x1b[1;36m"),
    };
    let display_path = problem
        .place
        .path
        .strip_prefix(workspace_root)
        .unwrap_or(&problem.place.path)
        .display();

    let mut out = String::new();
    match problem.code.as_deref() {
        Some(code) => {
            out.push_str(&format!(
                "{color}{label}[{code}]\x1b[0m\x1b[1m: {}\x1b[0m\n",
                problem.headline()
            ));
        }
        None => {
            out.push_str(&format!(
                "{color}{label}\x1b[0m\x1b[1m: {}\x1b[0m\n",
                problem.headline()
            ));
        }
    }
    out.push_str(&format!(
        "  \x1b[1;34m-->\x1b[0m {display_path}:{}:{}\n\n",
        problem.line, problem.column
    ));
    out
}

/// Formats the final `cargo check` completion summary line with ANSI color.
pub fn format_summary_ansi(errors: usize, warnings: usize) -> String {
    let plural = |n: usize, singular: &str| {
        if n == 1 {
            format!("1 {singular}")
        } else {
            format!("{n} {singular}s")
        }
    };
    if errors > 0 {
        let mut msg = format!(
            "\x1b[1;31merror\x1b[0m\x1b[1m: cargo check finished with {}\x1b[0m",
            plural(errors, "error")
        );
        if warnings > 0 {
            msg.push_str(&format!(
                " \x1b[33m({})\x1b[0m",
                plural(warnings, "warning")
            ));
        }
        msg
    } else if warnings > 0 {
        format!(
            "\x1b[1;33mFinished\x1b[0m `cargo check` with {}",
            plural(warnings, "warning")
        )
    } else {
        "\x1b[1;32mFinished\x1b[0m `cargo check` with no errors or warnings".to_owned()
    }
}

/// Adds ANSI colors to plain (non-ANSI) rustc diagnostic text while keeping `path:line:col` spans
/// intact so terminal link detection highlights them cleanly.
fn colorize_rendered_diagnostic(rendered: &str) -> String {
    let mut out = String::with_capacity(rendered.len() + 128);
    for line in rendered.lines() {
        if let Some((prefix, rest)) = split_severity_line(line, "error") {
            out.push_str(&format!("\x1b[1;31m{prefix}\x1b[0m\x1b[1m{rest}\x1b[0m\n"));
        } else if let Some((prefix, rest)) = split_severity_line(line, "warning") {
            out.push_str(&format!("\x1b[1;33m{prefix}\x1b[0m\x1b[1m{rest}\x1b[0m\n"));
        } else if let Some(idx) = line.find("--> ") {
            let (indent, rest) = line.split_at(idx);
            let location = &rest[4..];
            out.push_str(&format!("{indent}\x1b[1;34m-->\x1b[0m {location}\n"));
        } else if line.trim_start().starts_with("= note:")
            || line.trim_start().starts_with("= help:")
            || line.starts_with("note:")
            || line.starts_with("help:")
        {
            out.push_str(&format!("\x1b[36m{line}\x1b[0m\n"));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push('\n');
    out
}

fn split_severity_line<'a>(line: &'a str, kind: &str) -> Option<(&'a str, &'a str)> {
    let after = line.strip_prefix(kind)?;
    if after.starts_with(':') {
        Some((&line[..kind.len()], after))
    } else if after.starts_with('[')
        && let Some(close) = after.find("]:")
    {
        let split = kind.len() + close + 1;
        Some((&line[..split], &line[split..]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refractor_lsp::{Place, Position};
    use std::path::PathBuf;

    fn sample_problem(weight: Weight, rendered: Option<&str>) -> ProjectProblem {
        ProjectProblem {
            weight,
            message: "cannot find value `foo` in this scope".to_owned(),
            code: Some("E0425".to_owned()),
            line: 12,
            column: 5,
            place: Place {
                path: PathBuf::from("/workspace/src/main.rs"),
                at: Position {
                    line: 11,
                    character: 4,
                },
                end: Position {
                    line: 11,
                    character: 7,
                },
            },
            rendered: rendered.map(str::to_owned),
        }
    }

    #[test]
    fn format_diagnostic_ansi_uses_rendered_output_and_keeps_clickable_location() {
        let rendered = "error[E0425]: cannot find value `foo`\n --> src/main.rs:12:5\n  |\n12 |     foo\n  |     ^^^ not found\n";
        let problem = sample_problem(Weight::Error, Some(rendered));
        let formatted = format_diagnostic_ansi(&problem, Path::new("/workspace"));
        assert!(formatted.contains("\x1b[1;31merror[E0425]\x1b[0m"));
        assert!(formatted.contains("src/main.rs:12:5"));
    }

    #[test]
    fn format_diagnostic_ansi_falls_back_to_relative_path_when_rendered_is_missing() {
        let problem = sample_problem(Weight::Warning, None);
        let formatted = format_diagnostic_ansi(&problem, Path::new("/workspace"));
        assert!(formatted.contains("\x1b[1;33mwarning[E0425]\x1b[0m"));
        assert!(formatted.contains("src/main.rs:12:5"));
    }

    #[test]
    fn cargo_output_writes_and_clears_terminal_buffer() {
        let mut output = CargoOutput::new();
        let before = output.generation();
        output.clear("cargo check");
        assert!(output.is_running());
        assert!(output.generation() > before);

        output.write_progress("Checking ureq");
        let after_first = output.generation();
        // Duplicate consecutive progress lines are skipped.
        output.write_progress("Checking ureq");
        assert_eq!(output.generation(), after_first);

        let text = output.with_terminal(|term| {
            term.visible_row(0)
                .map(|row| {
                    row.cells()
                        .iter()
                        .map(|c| c.c)
                        .collect::<String>()
                })
                .unwrap_or_default()
        });
        assert!(text.contains("Checking ureq"), "got: {text:?}");
    }
}
