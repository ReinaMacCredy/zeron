//! A script that is still being written (a `visual` fence in a reply, mid-stream): what to run of
//! it so far. The text is cut where an element or a statement last ended, and what it left open
//! (strings, tables, calls, functions) is closed.

use crate::{NodeKind, Report, Visual, exercise_draws};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Close {
    Str(u8),
    Long(usize),
    Tmpl,
    Interp,
    Brace,
    Paren,
    Bracket,
    End,
    Until,
}

struct Lexed {
    safe: Vec<(usize, Vec<Close>)>,
    end: Vec<Close>,
    line_comment: bool,
}

fn long_open(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i + 1;
    while b.get(j) == Some(&b'=') {
        j += 1;
    }
    (b.get(j) == Some(&b'[')).then_some(j - i - 1)
}

fn lex(src: &str) -> Lexed {
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut stack: Vec<Close> = Vec::new();
    let mut safe = Vec::new();
    let mut line_comment = false;
    // Whether the last token leaves us where an expression starts: tells an if expression from an if statement.
    let mut prev_expr = false;
    while i < n {
        match stack.last().copied() {
            Some(Close::Str(q)) => {
                if b[i] == b'\\' {
                    i += 2;
                } else {
                    if b[i] == q || b[i] == b'\n' {
                        stack.pop();
                    }
                    i += 1;
                }
                continue;
            }
            Some(Close::Long(level)) => {
                if b[i] == b']' {
                    let mut j = i + 1;
                    while j < n && b[j] == b'=' {
                        j += 1;
                    }
                    if j - i - 1 == level && b.get(j) == Some(&b']') {
                        stack.pop();
                        i = j + 1;
                        continue;
                    }
                }
                i += 1;
                continue;
            }
            Some(Close::Tmpl) => {
                match b[i] {
                    b'\\' => i += 2,
                    b'`' => {
                        stack.pop();
                        i += 1;
                    }
                    b'{' => {
                        stack.push(Close::Interp);
                        i += 1;
                    }
                    _ => i += 1,
                }
                continue;
            }
            _ => {}
        }
        let c = b[i];
        if c == b'-' && b.get(i + 1) == Some(&b'-') {
            if let Some(level) = long_open(b, i + 2) {
                stack.push(Close::Long(level));
                i += 2 + level + 2;
                continue;
            }
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            line_comment = i >= n;
            continue;
        }
        match c {
            b'"' | b'\'' => {
                stack.push(Close::Str(c));
                prev_expr = false;
                i += 1;
            }
            b'`' => {
                stack.push(Close::Tmpl);
                prev_expr = false;
                i += 1;
            }
            b'[' => {
                if let Some(level) = long_open(b, i) {
                    stack.push(Close::Long(level));
                    i += level + 2;
                } else {
                    stack.push(Close::Bracket);
                    i += 1;
                }
                prev_expr = true;
            }
            b']' => {
                if stack.last() == Some(&Close::Bracket) {
                    stack.pop();
                }
                prev_expr = false;
                i += 1;
            }
            b'{' => {
                stack.push(Close::Brace);
                prev_expr = true;
                i += 1;
                safe.push((i, stack.clone()));
            }
            b'}' => {
                if matches!(stack.last(), Some(Close::Brace | Close::Interp)) {
                    stack.pop();
                }
                prev_expr = false;
                i += 1;
            }
            b'(' => {
                stack.push(Close::Paren);
                prev_expr = true;
                i += 1;
                safe.push((i, stack.clone()));
            }
            b')' => {
                if stack.last() == Some(&Close::Paren) {
                    stack.pop();
                }
                prev_expr = false;
                i += 1;
            }
            b',' | b';' | b'\n' => {
                if c != b'\n' {
                    prev_expr = true;
                }
                i += 1;
                safe.push((i, stack.clone()));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                while i < n && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let word = &src[start..i];
                let was_expr = prev_expr;
                prev_expr = matches!(word, "return" | "and" | "or" | "not");
                match word {
                    "function" | "do" => stack.push(Close::End),
                    "if" if !was_expr => stack.push(Close::End),
                    "repeat" => stack.push(Close::Until),
                    "until" => {
                        if stack.last() == Some(&Close::Until) {
                            stack.pop();
                        }
                    }
                    "end" => {
                        if stack.last() == Some(&Close::End) {
                            stack.pop();
                        }
                    }
                    _ => {}
                }
            }
            c if c.is_ascii_whitespace() => i += 1,
            c if c.is_ascii_digit() => {
                prev_expr = false;
                i += 1;
            }
            b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'<' | b'>' | b'~' | b'.' | b'#' => {
                prev_expr = true;
                i += 1;
            }
            _ => {
                prev_expr = false;
                i += 1;
            }
        }
    }
    Lexed {
        safe,
        end: stack,
        line_comment,
    }
}

fn closers(stack: &[Close], line_comment: bool) -> String {
    let mut out = String::new();
    let mut newline = line_comment;
    for close in stack.iter().rev() {
        match close {
            Close::Str(q) => out.push(*q as char),
            Close::Long(level) => {
                out.push(']');
                out.push_str(&"=".repeat(*level));
                out.push(']');
            }
            Close::Tmpl => out.push('`'),
            Close::Interp => out.push('}'),
            other => {
                if newline {
                    out.push('\n');
                    newline = false;
                }
                out.push_str(match other {
                    Close::Brace => " }",
                    Close::Paren => " )",
                    Close::Bracket => " ]",
                    Close::End => " end",
                    _ => " until true",
                });
            }
        }
    }
    out
}

/// How many cuts are tried for one prefix before it waits for more text.
const TRIES: usize = 12;

/// The sources to try for a script cut at `prefix`, the longest first: the cut itself, then earlier
/// points where an element or a statement had just ended.
fn candidates(prefix: &str) -> Vec<String> {
    let lexed = lex(prefix);
    let mut head = prefix;
    if matches!(lexed.end.last(), Some(Close::Str(_) | Close::Tmpl)) {
        let slashes = head.bytes().rev().take_while(|c| *c == b'\\').count();
        if slashes % 2 == 1 {
            head = &head[..head.len() - 1];
        }
    }
    let mut out = vec![format!("{head}{}", closers(&lexed.end, lexed.line_comment))];
    for (pos, stack) in lexed
        .safe
        .iter()
        .rev()
        .filter(|(pos, _)| *pos < prefix.len())
        .take(TRIES - 1)
    {
        out.push(format!("{}{}", &prefix[..*pos], closers(stack, false)));
    }
    out
}

impl Visual {
    /// The most of an unfinished script that loads, renders and draws something, with the source
    /// that made it. None while nothing of it can be shown yet.
    pub fn load_partial(prefix: &str, seed: u64) -> Option<(Self, String)> {
        Self::load_partial_for(prefix, seed, None)
    }

    pub fn load_partial_at(prefix: &str, seed: u64, text_scale: f32) -> Option<(Self, String)> {
        Self::load_partial_for(prefix, seed, Some(text_scale))
    }

    fn load_partial_for(
        prefix: &str,
        seed: u64,
        text_scale: Option<f32>,
    ) -> Option<(Self, String)> {
        candidates(prefix).into_iter().find_map(|source| {
            let mut visual = Self::load_for(&source, seed, &[], text_scale).ok()?;
            let tree = visual.render().ok()?;
            let mut report = Report::default();
            exercise_draws(&mut visual, &tree, &mut report).ok()?;
            let empty = report.nodes == 1
                && matches!(tree.kind, NodeKind::Stack(_) | NodeKind::Grid { .. });
            (!empty).then_some((visual, source))
        })
    }
}
