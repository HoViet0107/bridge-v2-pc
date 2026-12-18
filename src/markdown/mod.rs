use crate::orchestration::plan::{extract_plan_from_markdown, WorkflowPlanProposal};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedInlineRun {
    pub text: String,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMdBlock {
    pub kind: String,        // "h1"|"h2"|"h3"|"p"|"bullet"|"ordered"|"quote"|"code"|"table_header"|"table_row"|"hr"|"link_row"
    pub text: String,        // Clean readable text (no raw Markdown syntax)
    pub lead_bold: String,   // Optional leading bold span (e.g. "Đúng rồi." or "Scope:")
    pub runs: Vec<ParsedInlineRun>, // Populated when block contains inline bold/italic/code styling
    pub prefix: String,      // "•" or "1."
    pub indent_level: i32,
    pub code_lang: String,
    pub raw_code: String,    // Exact code text for Copy action
    pub link_label: String,
    pub link_target: String, // Validated safe URL or local file path; empty if unsafe/non-link
    pub col1: String,
    pub col2: String,
    pub col3: String,
    pub col4: String,
    pub col1_runs: Vec<ParsedInlineRun>,
    pub col2_runs: Vec<ParsedInlineRun>,
    pub col3_runs: Vec<ParsedInlineRun>,
    pub col4_runs: Vec<ParsedInlineRun>,
    pub col_count: i32,
}

impl ParsedMdBlock {
    fn new(kind: &str) -> Self {
        Self {
            kind: kind.to_string(),
            text: String::new(),
            lead_bold: String::new(),
            runs: Vec::new(),
            prefix: String::new(),
            indent_level: 0,
            code_lang: String::new(),
            raw_code: String::new(),
            link_label: String::new(),
            link_target: String::new(),
            col1: String::new(),
            col2: String::new(),
            col3: String::new(),
            col4: String::new(),
            col1_runs: Vec::new(),
            col2_runs: Vec::new(),
            col3_runs: Vec::new(),
            col4_runs: Vec::new(),
            col_count: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafeLinkAction {
    OpenExternalUrl(String),
    OpenLocalFile(PathBuf),
    Rejected(String),
}

/// Validates link targets strictly so untrusted Markdown can NEVER trigger scripts,
/// shell commands, `javascript:`/`data:` URIs, or unverified executables.
pub fn validate_safe_link_target(raw_target: &str, workspace_root: &str) -> SafeLinkAction {
    let trimmed = raw_target.trim();
    if trimmed.is_empty() {
        return SafeLinkAction::Rejected("Empty link target.".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    for forbidden in [
        "javascript:",
        "vbscript:",
        "data:",
        "blob:",
        "cmd:",
        "powershell:",
        "ms-msdt:",
        "search-ms:",
    ] {
        if lower.starts_with(forbidden) {
            return SafeLinkAction::Rejected(format!(
                "Blocked unsafe URI scheme '{}' in untrusted message content.",
                forbidden
            ));
        }
    }

    if lower.starts_with("http://") || lower.starts_with("https://") {
        if trimmed.chars().any(|c| c.is_control() || c == '"' || c == '\'') {
            return SafeLinkAction::Rejected("Blocked malformed URL with control/quote characters.".into());
        }
        return SafeLinkAction::OpenExternalUrl(trimmed.to_string());
    }

    if let Some(rest) = trimmed
        .strip_prefix("file:///")
        .or_else(|| trimmed.strip_prefix("FILE:///"))
    {
        let decoded = percent_decode_basic(rest);
        let path_str = decoded.split('#').next().unwrap_or(&decoded).replace('/', "\\");
        let p = PathBuf::from(&path_str);
        return validate_local_file_path(p);
    }

    // Plain local path (absolute Windows path or workspace-relative path)
    let stripped = trimmed.split('#').next().unwrap_or(trimmed);
    let candidate = if Path::new(stripped).is_absolute() {
        PathBuf::from(stripped)
    } else if !workspace_root.trim().is_empty() {
        Path::new(workspace_root).join(stripped)
    } else {
        PathBuf::from(stripped)
    };
    validate_local_file_path(candidate)
}

fn validate_local_file_path(p: PathBuf) -> SafeLinkAction {
    if !p.exists() {
        return SafeLinkAction::Rejected(format!(
            "Local reference does not exist on disk: {}",
            p.display()
        ));
    }
    // Never auto-launch executables or scripts via Markdown links!
    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
        let e = ext.to_ascii_lowercase();
        if matches!(
            e.as_str(),
            "exe" | "bat" | "cmd" | "ps1" | "vbs" | "js" | "msi" | "com" | "scr" | "hta" | "lnk"
        ) {
            return SafeLinkAction::Rejected(format!(
                "Refused opening executable/script file '.{}' from Markdown link.",
                e
            ));
        }
    }
    SafeLinkAction::OpenLocalFile(p)
}

fn percent_decode_basic(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn sanitize_link_for_display(dest: &str) -> String {
    let trimmed = dest.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file:///")
    {
        if !trimmed.chars().any(|c| c.is_control()) {
            return trimmed.to_string();
        }
    }
    // Allow relative doc/code paths without dangerous schemes
    if !lower.contains(':') || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':') {
        if !trimmed.chars().any(|c| c.is_control()) {
            return trimmed.to_string();
        }
    }
    String::new()
}

#[derive(Debug, Clone)]
struct RawSpan {
    text: String,
    is_bold: bool,
    is_italic: bool,
    is_code: bool,
}

struct InlineAccum {
    spans: Vec<RawSpan>,
    text: String,
    lead_bold: String,
    at_start: bool,
    strong_depth: usize,
    emphasis_depth: usize,
    links: Vec<(String, String)>, // (label, safe_target)
    cur_link_target: Option<String>,
    cur_link_label: String,
}

impl InlineAccum {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            text: String::new(),
            lead_bold: String::new(),
            at_start: true,
            strong_depth: 0,
            emphasis_depth: 0,
            links: Vec::new(),
            cur_link_target: None,
            cur_link_label: String::new(),
        }
    }

    fn push_span(&mut self, s: &str, is_bold: bool, is_italic: bool, is_code: bool) {
        if s.is_empty() {
            return;
        }
        if !is_code {
            if let Some(last) = self.spans.last_mut() {
                if !last.is_code && last.is_bold == is_bold && last.is_italic == is_italic {
                    last.text.push_str(s);
                    return;
                }
            }
        }
        self.spans.push(RawSpan {
            text: s.to_string(),
            is_bold,
            is_italic,
            is_code,
        });
    }

    fn push_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let is_bold = self.strong_depth > 0;
        let is_italic = self.emphasis_depth > 0;
        self.push_span(s, is_bold, is_italic, false);

        if self.cur_link_target.is_some() {
            self.cur_link_label.push_str(s);
        }
        if self.at_start && is_bold && self.text.is_empty() {
            self.lead_bold.push_str(s);
        } else {
            if !s.trim().is_empty() {
                self.at_start = false;
            }
            self.text.push_str(s);
        }
    }

    fn push_inline_code(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let is_bold = self.strong_depth > 0;
        let is_italic = self.emphasis_depth > 0;
        self.push_span(s, is_bold, is_italic, true);

        if self.cur_link_target.is_some() {
            self.cur_link_label.push_str(s);
        }
        if self.at_start && is_bold && self.text.is_empty() {
            self.lead_bold.push_str(s);
        } else {
            self.at_start = false;
            self.text.push_str(s);
        }
    }

    fn start_strong(&mut self) {
        self.strong_depth += 1;
    }

    fn end_strong(&mut self) {
        self.strong_depth = self.strong_depth.saturating_sub(1);
        if self.strong_depth == 0 && !self.lead_bold.is_empty() {
            self.at_start = false;
        }
    }

    fn start_emphasis(&mut self) {
        self.emphasis_depth += 1;
    }

    fn end_emphasis(&mut self) {
        self.emphasis_depth = self.emphasis_depth.saturating_sub(1);
    }

    fn start_link(&mut self, dest: &str) {
        let safe = sanitize_link_for_display(dest);
        self.cur_link_target = Some(safe);
        self.cur_link_label.clear();
    }

    fn end_link(&mut self) {
        if let Some(target) = self.cur_link_target.take() {
            if !target.is_empty() {
                let label = if self.cur_link_label.trim().is_empty() {
                    target.clone()
                } else {
                    self.cur_link_label.trim().to_string()
                };
                if !self.links.iter().any(|(_, t)| t == &target) {
                    self.links.push((label, target));
                }
            }
        }
        self.cur_link_label.clear();
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.lead_bold.trim().is_empty()
    }

    fn build_inline_runs(&self, chunk_long_code: bool) -> Vec<ParsedInlineRun> {
        let has_style = self
            .spans
            .iter()
            .any(|sp| sp.is_bold || sp.is_italic || sp.is_code);
        if !has_style {
            return Vec::new();
        }

        let mut cleaned_spans = self.spans.clone();
        if let Some(last) = cleaned_spans.last_mut() {
            if !last.is_code {
                last.text = clean_incomplete_markers(&last.text);
            }
        }

        // Tokenize non-code spans into word-level tokens (attaching trailing spaces to each token)
        // so Slint FlexboxLayout wraps naturally at word boundaries without creating per-character widgets.
        let mut runs: Vec<ParsedInlineRun> = Vec::new();
        for sp in &cleaned_spans {
            if sp.text.is_empty() {
                continue;
            }
            if sp.is_code {
                if chunk_long_code {
                    push_chunked_inline_code(&sp.text, sp.is_bold, sp.is_italic, &mut runs);
                } else {
                    runs.push(ParsedInlineRun {
                        text: sp.text.clone(),
                        is_bold: sp.is_bold,
                        is_italic: sp.is_italic,
                        is_code: true,
                    });
                }
                continue;
            }
            tokenize_styled_words(&sp.text, sp.is_bold, sp.is_italic, &mut runs);
        }

        // Trim leading whitespace on first non-code run and trailing whitespace on last non-code run
        while let Some(first) = runs.first_mut() {
            if first.is_code {
                break;
            }
            let trimmed = first.text.trim_start();
            if trimmed.is_empty() {
                runs.remove(0);
            } else {
                first.text = trimmed.to_string();
                break;
            }
        }
        while let Some(last) = runs.last_mut() {
            if last.is_code {
                break;
            }
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                runs.pop();
            } else {
                last.text = trimmed.to_string();
                break;
            }
        }

        // Keep per-block widget count bounded safely even on very long styled paragraphs
        const MAX_RUNS_PER_BLOCK: usize = 160;
        if runs.len() > MAX_RUNS_PER_BLOCK {
            let tail = runs.split_off(MAX_RUNS_PER_BLOCK - 1);
            let mut merged = String::new();
            for r in tail {
                merged.push_str(&r.text);
            }
            if !merged.is_empty() {
                runs.push(ParsedInlineRun {
                    text: merged,
                    is_bold: false,
                    is_italic: false,
                    is_code: false,
                });
            }
        }

        runs
    }

    fn finalize_cell(&mut self) -> (String, Vec<ParsedInlineRun>) {
        let mut full = String::new();
        if !self.lead_bold.is_empty() {
            full.push_str(&self.lead_bold);
        }
        full.push_str(&self.text);
        let plain = clean_incomplete_markers(full.trim());
        let runs = self.build_inline_runs(true);
        self.reset();
        (plain, runs)
    }

    fn finalize_into(
        &mut self,
        kind: &str,
        prefix: String,
        indent_level: i32,
        out: &mut Vec<ParsedMdBlock>,
    ) {
        if self.is_empty() && self.links.is_empty() {
            self.reset();
            return;
        }

        // If `lead_bold` was collected at start of a heading, fold it directly into text
        if matches!(kind, "h1" | "h2" | "h3") {
            let mut full = String::new();
            if !self.lead_bold.is_empty() {
                full.push_str(&self.lead_bold);
            }
            full.push_str(&self.text);
            let mut b = ParsedMdBlock::new(kind);
            b.text = clean_incomplete_markers(full.trim());
            if !b.text.is_empty() {
                out.push(b);
            }
        } else {
            let mut b = ParsedMdBlock::new(kind);
            b.prefix = prefix;
            b.indent_level = indent_level;
            b.lead_bold = clean_incomplete_markers(self.lead_bold.trim());
            b.text = clean_incomplete_markers(self.text.trim());
            b.runs = self.build_inline_runs(false);
            if !b.lead_bold.is_empty() || !b.text.is_empty() || !b.runs.is_empty() {
                out.push(b);
            }
        }

        for (label, target) in self.links.drain(..) {
            let mut lb = ParsedMdBlock::new("link_row");
            lb.link_label = label;
            lb.link_target = target;
            lb.indent_level = indent_level;
            out.push(lb);
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.spans.clear();
        self.text.clear();
        self.lead_bold.clear();
        self.at_start = true;
        self.strong_depth = 0;
        self.emphasis_depth = 0;
        self.links.clear();
        self.cur_link_target = None;
        self.cur_link_label.clear();
    }
}

/// Splits non-code text into compact word-boundary chunks (up to ~24 chars per same-style run)
/// with trailing spaces preserved, so Slint FlexboxLayout wraps naturally while keeping widget
/// count and memory overhead low on long multi-page conversations.
fn tokenize_styled_words(
    s: &str,
    is_bold: bool,
    is_italic: bool,
    out: &mut Vec<ParsedInlineRun>,
) {
    const MAX_CHUNK_CHARS: usize = 18;
    let mut chars = s.char_indices().peekable();
    while let Some(&(start, first_ch)) = chars.peek() {
        if first_ch.is_whitespace() {
            // Standalone leading whitespace (e.g. immediately after an inline code chip or bold run)
            let mut end = start;
            while let Some(&(idx, ch)) = chars.peek() {
                if !ch.is_whitespace() {
                    break;
                }
                end = idx + ch.len_utf8();
                chars.next();
            }
            let ws = &s[start..end];
            if let Some(prev) = out.last_mut() {
                if !prev.is_code && prev.is_bold == is_bold && prev.is_italic == is_italic {
                    prev.text.push_str(ws);
                    continue;
                }
            }
            out.push(ParsedInlineRun {
                text: ws.to_string(),
                is_bold,
                is_italic,
                is_code: false,
            });
        } else {
            let mut end = start;
            while let Some(&(idx, ch)) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                end = idx + ch.len_utf8();
                chars.next();
            }
            while let Some(&(idx, ch)) = chars.peek() {
                if !ch.is_whitespace() {
                    break;
                }
                end = idx + ch.len_utf8();
                chars.next();
            }
            let token = &s[start..end];
            let token_chars = token.chars().count();
            if token_chars > 36 && (token.contains('\\') || token.contains('/')) {
                split_long_path_token(token, is_bold, is_italic, out);
            } else {
                // Coalesce short adjacent words of the exact same style into <=24-char chunks
                // to dramatically reduce Slint FlexboxLayout repeater item memory.
                if let Some(prev) = out.last_mut() {
                    if !prev.is_code
                        && prev.is_bold == is_bold
                        && prev.is_italic == is_italic
                        && prev.text.chars().count() + token_chars <= MAX_CHUNK_CHARS
                    {
                        prev.text.push_str(token);
                        continue;
                    }
                }
                out.push(ParsedInlineRun {
                    text: token.to_string(),
                    is_bold,
                    is_italic,
                    is_code: false,
                });
            }
        }
    }
}

/// Splits an unusually long inline code token (>20 chars, such as a 64-hex SHA-256 or long CLI command)
/// into bounded <=20-char runs preferring spaces/slashes/hyphens so Slint FlexboxLayout wraps cleanly
/// inside narrow 2-column and 3-column Markdown table cells without clipping or overlapping neighbors.
fn push_chunked_inline_code(
    code: &str,
    is_bold: bool,
    is_italic: bool,
    out: &mut Vec<ParsedInlineRun>,
) {
    const MAX_CODE_CHUNK_CHARS: usize = 20;
    if code.chars().count() <= MAX_CODE_CHUNK_CHARS {
        out.push(ParsedInlineRun {
            text: code.to_string(),
            is_bold,
            is_italic,
            is_code: true,
        });
        return;
    }

    let mut chunk_start = 0usize;
    let mut chars_in_chunk = 0usize;
    let mut last_break_end: Option<usize> = None;

    for (idx, ch) in code.char_indices() {
        chars_in_chunk += 1;
        if matches!(ch, ' ' | '/' | '\\' | '-' | '_' | '.' | '=') {
            last_break_end = Some(idx + ch.len_utf8());
        }
        if chars_in_chunk >= MAX_CODE_CHUNK_CHARS {
            let split_at = last_break_end
                .filter(|&pos| pos > chunk_start && code[chunk_start..pos].chars().count() >= 6)
                .unwrap_or_else(|| idx + ch.len_utf8());
            if split_at > chunk_start {
                out.push(ParsedInlineRun {
                    text: code[chunk_start..split_at].to_string(),
                    is_bold,
                    is_italic,
                    is_code: true,
                });
                chunk_start = split_at;
                chars_in_chunk = code[chunk_start..idx + ch.len_utf8()].chars().count();
                last_break_end = None;
            }
        }
    }
    if chunk_start < code.len() {
        out.push(ParsedInlineRun {
            text: code[chunk_start..].to_string(),
            is_bold,
            is_italic,
            is_code: true,
        });
    }
}

/// Splits an unusually long unbroken path/URL token (>24 chars) after path separators (`\` or `/`)
/// so FlexboxLayout wraps long paths naturally on narrow windows without adding spaces or clipping.
fn split_long_path_token(
    token: &str,
    is_bold: bool,
    is_italic: bool,
    out: &mut Vec<ParsedInlineRun>,
) {
    let mut chunk_start = 0usize;
    let mut chars_in_chunk = 0usize;
    let mut last_sep_end: Option<usize> = None;

    for (idx, ch) in token.char_indices() {
        chars_in_chunk += 1;
        if ch == '\\' || ch == '/' {
            last_sep_end = Some(idx + ch.len_utf8());
        }
        if chars_in_chunk >= 30 {
            if let Some(split_at) = last_sep_end {
                if split_at > chunk_start {
                    out.push(ParsedInlineRun {
                        text: token[chunk_start..split_at].to_string(),
                        is_bold,
                        is_italic,
                        is_code: false,
                    });
                    chunk_start = split_at;
                    chars_in_chunk = token[chunk_start..idx + ch.len_utf8()].chars().count();
                    last_sep_end = None;
                }
            }
        }
    }
    if chunk_start < token.len() {
        out.push(ParsedInlineRun {
            text: token[chunk_start..].to_string(),
            is_bold,
            is_italic,
            is_code: false,
        });
    }
}

/// Cleans trailing/unclosed Markdown syntax markers during mid-stream partial messages.
fn clean_incomplete_markers(s: &str) -> String {
    let mut out = s.to_string();
    // Avoid exposing dangling `**`, `*`, or `` ` `` at end of an active stream chunk
    if out.ends_with("***") && out.matches("***").count() % 2 == 1 {
        out.truncate(out.len() - 3);
    } else if out.ends_with("**") && out.matches("**").count() % 2 == 1 {
        out.truncate(out.len() - 2);
    } else if out.ends_with('`') && out.matches('`').count() % 2 == 1 {
        out.truncate(out.len() - 1);
    }
    out
}

/// Protects recognizable Windows paths in Markdown prose before CommonMark parsing so
/// `pulldown-cmark` does not strip backslashes before dot-prefixed segments (`\.future`, `\.git`)
/// or collapse UNC prefixes (`\\server\share`) or misinterpret underscores (`_`) as italics.
/// Fenced code blocks, inline code spans, link destinations, and non-path CommonMark escapes
/// (`\*`, `\#`, `1\.`) remain untouched.
pub fn protect_windows_paths_for_cmark(input: &str) -> String {
    if !input.contains('\\') {
        return input.to_string();
    }

    let mut out = String::with_capacity(input.len() + 32);
    let mut fence: Option<(char, usize)> = None;

    for segment in input.split_inclusive('\n') {
        let (line_body, line_ending) = if let Some(stripped) = segment.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = segment.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (segment, "")
        };

        // Check CommonMark code fence opening/closing (up to 3 leading spaces)
        let leading_spaces = line_body.bytes().take_while(|&b| b == b' ').count();
        if leading_spaces <= 3 {
            let trimmed = &line_body[leading_spaces..];
            if let Some((fch, flen)) = fence {
                let run_len = trimmed.chars().take_while(|&c| c == fch).count();
                if run_len >= flen && trimmed[run_len..].trim().is_empty() {
                    fence = None;
                }
                out.push_str(line_body);
                out.push_str(line_ending);
                continue;
            } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let fch = trimmed.chars().next().unwrap();
                let run_len = trimmed.chars().take_while(|&c| c == fch).count();
                if fch == '~' || !trimmed[run_len..].contains('`') {
                    fence = Some((fch, run_len));
                    out.push_str(line_body);
                    out.push_str(line_ending);
                    continue;
                }
            }
        }

        if fence.is_some() || !line_body.contains('\\') {
            out.push_str(line_body);
            out.push_str(line_ending);
            continue;
        }

        protect_windows_paths_in_line(line_body, &mut out);
        out.push_str(line_ending);
    }

    out
}

fn is_path_start_boundary(line: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = line[..idx].chars().next_back().unwrap_or(' ');
    prev.is_whitespace()
        || matches!(
            prev,
            '(' | '[' | '{' | '"' | '\'' | '*' | '_' | '<' | ':' | '=' | ',' | ';' | '|'
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WinPathKind {
    Drive,
    Unc,
    Relative,
}

fn match_win_path_start(line: &str, idx: usize) -> Option<WinPathKind> {
    if !is_path_start_boundary(line, idx) {
        return None;
    }
    let bytes = line.as_bytes();
    let rem = &bytes[idx..];

    // Absolute Windows drive path: `C:\...`
    if rem.len() >= 3 && rem[0].is_ascii_alphabetic() && rem[1] == b':' && rem[2] == b'\\' {
        if rem.len() == 3 || !rem[3].is_ascii_whitespace() {
            return Some(WinPathKind::Drive);
        }
    }

    // UNC path: `\\server\share...`
    if rem.len() >= 5 && rem[0] == b'\\' && rem[1] == b'\\' {
        let host_first = rem[2];
        if host_first.is_ascii_alphanumeric() || host_first == b'_' || host_first == b'-' {
            // Confirm there is a separating `\` for `\share` before whitespace or sentence delimiter
            let mut j = 2;
            while j < rem.len() {
                let b = rem[j];
                if b == b'\\' {
                    if j > 2 && j + 1 < rem.len() && !rem[j + 1].is_ascii_whitespace() {
                        return Some(WinPathKind::Unc);
                    }
                    break;
                }
                if b.is_ascii_whitespace()
                    || matches!(b, b'`' | b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b',')
                {
                    break;
                }
                j += 1;
            }
        }
    }

    // Relative Windows path: `.\...` or `..\...`
    if rem.len() >= 3 && rem[0] == b'.' && rem[1] == b'\\' {
        let next = rem[2];
        if !next.is_ascii_whitespace() && next != b'\\' && next != b'`' {
            return Some(WinPathKind::Relative);
        }
    }
    if rem.len() >= 4 && rem[0] == b'.' && rem[1] == b'.' && rem[2] == b'\\' {
        let next = rem[3];
        if !next.is_ascii_whitespace() && next != b'\\' && next != b'`' {
            return Some(WinPathKind::Relative);
        }
    }

    None
}

fn is_path_hard_stop(ch: char) -> bool {
    matches!(
        ch,
        '\r' | '\n' | '`' | '<' | '>' | '"' | '|' | '*' | ')' | ']' | '}' | ';' | ','
    )
}

fn looks_like_spaced_path_continuation(rest: &str) -> bool {
    // Look ahead on the same line after a single space for another `\` within 48 bytes
    // without crossing hard sentence/Markdown boundaries (handles `C:\Program Files\Bridge V2\bridge-v2.exe`
    // and Vietnamese directory names like `C:\Dự án\.cấu hình\tệp tin.md`).
    let mut seen_non_space = false;
    let mut checked = 0usize;
    for ch in rest.chars() {
        if checked >= 48 || is_path_hard_stop(ch) {
            return false;
        }
        if ch == '\\' {
            return seen_non_space;
        }
        if !ch.is_whitespace() {
            seen_non_space = true;
        }
        checked += ch.len_utf8();
    }
    false
}

fn find_win_path_end(line: &str, start: usize, kind: WinPathKind) -> usize {
    let mut end = start;
    let mut iter = line[start..].char_indices().peekable();
    while let Some((rel, ch)) = iter.next() {
        let abs = start + rel;
        if is_path_hard_stop(ch) {
            break;
        }
        if ch == ' ' {
            if matches!(kind, WinPathKind::Drive | WinPathKind::Unc) {
                let after_space = &line[abs + 1..];
                if looks_like_spaced_path_continuation(after_space) {
                    end = abs + 1;
                    continue;
                }
            }
            break;
        }
        if ch.is_whitespace() {
            break;
        }
        end = abs + ch.len_utf8();
    }

    // Trim trailing sentence punctuation (e.g. period or colon at end of a prose sentence)
    while end > start + 2 {
        let last = line[start..end].chars().next_back().unwrap();
        if matches!(last, '.' | ':' | '?' | '!' | '\'') {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn emit_cmark_protected_path(path_slice: &str, kind: WinPathKind, out: &mut String) {
    let mut chars = path_slice.chars().peekable();

    // For UNC paths (`\\server\share`), double the leading `\\` -> `\\\\` so CommonMark keeps `\\`
    if kind == WinPathKind::Unc && path_slice.starts_with("\\\\") {
        out.push_str("\\\\\\\\");
        chars.next();
        chars.next();
    }

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next_ch) = chars.peek() {
                if next_ch.is_ascii_punctuation() {
                    // Emit `\\` before punctuation (e.g. `\.future` -> `\\.future`, `\_dir` -> `\\_dir`)
                    // so CommonMark unescapes `\\` -> `\` and preserves the following punctuation verbatim.
                    out.push_str("\\\\");
                    continue;
                }
            }
            out.push('\\');
        } else if ch == '_' {
            // Escape underscores inside recognized paths so `foo_bar\baz_qux` never turns italic.
            out.push_str("\\_");
        } else {
            out.push(ch);
        }
    }
}

fn protect_windows_paths_in_line(line: &str, out: &mut String) {
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // Skip inline code spans (`` `...` ``) completely verbatim
        if bytes[i] == b'`' {
            let tick_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let tick_len = i - tick_start;
            let mut found_close = None;
            let mut j = i;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let close_start = j;
                    while j < bytes.len() && bytes[j] == b'`' {
                        j += 1;
                    }
                    if j - close_start == tick_len {
                        found_close = Some(j);
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            if let Some(close_end) = found_close {
                out.push_str(&line[tick_start..close_end]);
                i = close_end;
            } else {
                out.push_str(&line[tick_start..i]);
            }
            continue;
        }

        // Skip Markdown link destinations `](...)` verbatim so URLs and `file:///` remain untouched
        if bytes[i] == b']' && bytes.get(i + 1) == Some(&b'(') {
            let link_start = i;
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            out.push_str(&line[link_start..i]);
            continue;
        }

        // Check for a recognizable Windows path at `i`
        if let Some(kind) = match_win_path_start(line, i) {
            let end = find_win_path_end(line, i, kind);
            if end > i {
                emit_cmark_protected_path(&line[i..end], kind, out);
                i = end;
                continue;
            }
        }

        // Copy single UTF-8 char
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
}

#[derive(Debug, Clone, Copy)]
enum ListKind {
    Unordered,
    Ordered(u64),
}

/// Pure deterministic Markdown -> native Slint block parser using `pulldown-cmark`.
/// Safe for untrusted text: NEVER interprets HTML, scripts, images, or remote embeds.
pub fn parse_markdown_blocks(input: &str) -> Vec<ParsedMdBlock> {
    if input.trim().is_empty() {
        return vec![];
    }

    let protected = protect_windows_paths_for_cmark(input);

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);

    let parser = Parser::new_ext(&protected, opts);
    let mut out: Vec<ParsedMdBlock> = Vec::new();
    let mut accum = InlineAccum::new();

    let mut heading_kind: Option<&'static str> = None;
    let mut in_blockquote = false;
    let mut list_stack: Vec<ListKind> = Vec::new();
    let mut in_list_item = false;
    let mut current_item_prefix = String::new();
    let mut item_flushed_first_para = false;

    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    let mut in_table = false;
    let mut in_table_head = false;
    let mut table_row_cells: Vec<(String, Vec<ParsedInlineRun>)> = Vec::new();
    let mut cell_accum = InlineAccum::new();

    for ev in parser {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    heading_kind = Some(match level {
                        HeadingLevel::H1 => "h1",
                        HeadingLevel::H2 => "h2",
                        _ => "h3",
                    });
                    accum.reset();
                }
                Tag::Paragraph => {
                    if !in_list_item {
                        accum.reset();
                    }
                }
                Tag::BlockQuote(_) => {
                    in_blockquote = true;
                }
                Tag::List(start_num) => {
                    // Flush parent item's leading text before descending into nested list
                    if in_list_item && !accum.is_empty() {
                        let indent = (list_stack.len().saturating_sub(1)).min(3) as i32;
                        let kind = if current_item_prefix == "•" {
                            "bullet"
                        } else {
                            "ordered"
                        };
                        let pref = if item_flushed_first_para {
                            String::new()
                        } else {
                            item_flushed_first_para = true;
                            current_item_prefix.clone()
                        };
                        accum.finalize_into(kind, pref, indent, &mut out);
                    }
                    match start_num {
                        Some(n) => list_stack.push(ListKind::Ordered(n)),
                        None => list_stack.push(ListKind::Unordered),
                    }
                }
                Tag::Item => {
                    in_list_item = true;
                    item_flushed_first_para = false;
                    accum.reset();
                    current_item_prefix = match list_stack.last_mut() {
                        Some(ListKind::Ordered(n)) => {
                            let p = format!("{}.", *n);
                            *n += 1;
                            p
                        }
                        _ => "•".to_string(),
                    };
                }
                Tag::CodeBlock(kind) => {
                    if in_list_item && !accum.is_empty() {
                        let indent = (list_stack.len().saturating_sub(1)).min(3) as i32;
                        let lkind = if current_item_prefix == "•" {
                            "bullet"
                        } else {
                            "ordered"
                        };
                        let pref = if item_flushed_first_para {
                            String::new()
                        } else {
                            item_flushed_first_para = true;
                            current_item_prefix.clone()
                        };
                        accum.finalize_into(lkind, pref, indent, &mut out);
                    }
                    in_code_block = true;
                    code_buf.clear();
                    code_lang = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split_whitespace()
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::Table(_) => {
                    in_table = true;
                }
                Tag::TableHead => {
                    in_table_head = true;
                    table_row_cells.clear();
                }
                Tag::TableRow => {
                    table_row_cells.clear();
                }
                Tag::TableCell => {
                    cell_accum.reset();
                }
                Tag::Strong => {
                    if in_table {
                        cell_accum.start_strong();
                    } else {
                        accum.start_strong();
                    }
                }
                Tag::Emphasis => {
                    if in_table {
                        cell_accum.start_emphasis();
                    } else {
                        accum.start_emphasis();
                    }
                }
                Tag::Link { dest_url, .. } => {
                    if !in_table {
                        accum.start_link(&dest_url);
                    }
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(_) => {
                    let hk = heading_kind.take().unwrap_or("h2");
                    accum.finalize_into(hk, String::new(), 0, &mut out);
                }
                TagEnd::Paragraph => {
                    if in_list_item {
                        let indent = (list_stack.len().saturating_sub(1)).min(3) as i32;
                        let lkind = if current_item_prefix == "•" {
                            "bullet"
                        } else {
                            "ordered"
                        };
                        let pref = if item_flushed_first_para {
                            String::new()
                        } else {
                            item_flushed_first_para = true;
                            current_item_prefix.clone()
                        };
                        accum.finalize_into(lkind, pref, indent, &mut out);
                    } else if in_blockquote {
                        accum.finalize_into("quote", String::new(), 0, &mut out);
                    } else {
                        accum.finalize_into("p", String::new(), 0, &mut out);
                    }
                }
                TagEnd::BlockQuote(_) => {
                    if !accum.is_empty() {
                        accum.finalize_into("quote", String::new(), 0, &mut out);
                    }
                    in_blockquote = false;
                }
                TagEnd::Item => {
                    if !accum.is_empty() || !accum.links.is_empty() {
                        let indent = (list_stack.len().saturating_sub(1)).min(3) as i32;
                        let lkind = if current_item_prefix == "•" {
                            "bullet"
                        } else {
                            "ordered"
                        };
                        let pref = if item_flushed_first_para {
                            String::new()
                        } else {
                            current_item_prefix.clone()
                        };
                        accum.finalize_into(lkind, pref, indent, &mut out);
                    }
                    in_list_item = !list_stack.is_empty() && list_stack.len() > 1;
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        in_list_item = false;
                    }
                }
                TagEnd::CodeBlock => {
                    in_code_block = false;
                    let trimmed = code_buf.trim_end_matches('\n').to_string();
                    let mut b = ParsedMdBlock::new("code");
                    b.code_lang = if code_lang.is_empty() {
                        "text".to_string()
                    } else {
                        code_lang.clone()
                    };
                    b.raw_code = trimmed.clone();
                    b.text = trimmed;
                    out.push(b);
                    code_buf.clear();
                    code_lang.clear();
                }
                TagEnd::TableCell => {
                    table_row_cells.push(cell_accum.finalize_cell());
                }
                TagEnd::TableHead => {
                    push_table_row("table_header", &table_row_cells, &mut out);
                    table_row_cells.clear();
                    in_table_head = false;
                }
                TagEnd::TableRow => {
                    if !in_table_head {
                        push_table_row("table_row", &table_row_cells, &mut out);
                    }
                    table_row_cells.clear();
                }
                TagEnd::Table => {
                    in_table = false;
                    in_table_head = false;
                }
                TagEnd::Strong => {
                    if in_table {
                        cell_accum.end_strong();
                    } else {
                        accum.end_strong();
                    }
                }
                TagEnd::Emphasis => {
                    if in_table {
                        cell_accum.end_emphasis();
                    } else {
                        accum.end_emphasis();
                    }
                }
                TagEnd::Link => {
                    if !in_table {
                        accum.end_link();
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if in_code_block {
                    code_buf.push_str(&t);
                } else if in_table {
                    cell_accum.push_text(&t);
                } else {
                    accum.push_text(&t);
                }
            }
            Event::Code(c) => {
                if in_table {
                    cell_accum.push_inline_code(&c);
                } else {
                    accum.push_inline_code(&c);
                }
            }
            Event::SoftBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else if in_table {
                    cell_accum.push_text(" ");
                } else {
                    accum.push_text(" ");
                }
            }
            Event::HardBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else if in_table {
                    cell_accum.push_text(" ");
                } else if !in_list_item && !in_blockquote && heading_kind.is_none() {
                    // Flush current line as a paragraph so FlexboxLayout respects explicit hard breaks cleanly
                    accum.finalize_into("p", String::new(), 0, &mut out);
                } else {
                    accum.push_text("\n");
                }
            }
            Event::Rule => {
                out.push(ParsedMdBlock::new("hr"));
            }
            // Safe untrusted HTML handling: NEVER render or execute raw HTML; show as inert text.
            Event::Html(h) | Event::InlineHtml(h) => {
                let plain = h.trim();
                if !plain.is_empty() {
                    if in_table {
                        cell_accum.push_text(plain);
                    } else {
                        accum.push_text(plain);
                    }
                }
            }
            _ => {}
        }
    }

    // Flush any remaining partial content (e.g. mid-stream unclosed block)
    if in_code_block && !code_buf.is_empty() {
        let trimmed = code_buf.trim_end_matches('\n').to_string();
        let mut b = ParsedMdBlock::new("code");
        b.code_lang = if code_lang.is_empty() {
            "text".to_string()
        } else {
            code_lang
        };
        b.raw_code = trimmed.clone();
        b.text = trimmed;
        out.push(b);
    } else if !accum.is_empty() || !accum.links.is_empty() {
        accum.finalize_into("p", String::new(), 0, &mut out);
    }

    // Bound extreme block counts safely for UI responsiveness
    if out.len() > 250 {
        let extra = out.len() - 250;
        out.truncate(250);
        let mut note = ParsedMdBlock::new("quote");
        note.text = format!(
            "Rendered first 250 formatted blocks ({} additional blocks truncated for responsiveness; full text preserved in storage).",
            extra
        );
        out.push(note);
    }

    out
}

fn push_table_row(
    kind: &str,
    cells: &[(String, Vec<ParsedInlineRun>)],
    out: &mut Vec<ParsedMdBlock>,
) {
    if cells.is_empty() {
        return;
    }
    let mut b = ParsedMdBlock::new(kind);
    let n = cells.len();
    b.col_count = n.min(4) as i32;
    if let Some((c, r)) = cells.first() {
        b.col1 = c.clone();
        b.col1_runs = r.clone();
    }
    if let Some((c, r)) = cells.get(1) {
        b.col2 = c.clone();
        b.col2_runs = r.clone();
    }
    if let Some((c, r)) = cells.get(2) {
        b.col3 = c.clone();
        b.col3_runs = r.clone();
    }
    if n == 4 {
        b.col4 = cells[3].0.clone();
        b.col4_runs = cells[3].1.clone();
    } else if n > 4 {
        b.col4 = cells[3..]
            .iter()
            .map(|(c, _)| c.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
    }
    out.push(b);
}

/// Deterministic fallback/testable overflow estimator accounting for explicit line breaks,
/// wrapped lines at actual available width, font size, and max normal box height.
#[allow(dead_code)]
pub fn estimate_text_overflows_box(
    text: &str,
    available_width_px: f32,
    font_size_px: f32,
    max_height_px: f32,
) -> bool {
    if text.is_empty() || available_width_px <= 20.0 || font_size_px <= 4.0 {
        return false;
    }
    let avg_char_w = (font_size_px * 0.56).max(5.0);
    let chars_per_line = (available_width_px / avg_char_w).floor().max(8.0) as usize;
    let line_height = (font_size_px * 1.42).max(16.0);
    let max_lines = (max_height_px / line_height).floor().max(1.0) as usize;

    let mut visual_lines: usize = 0;
    for raw_line in text.split('\n') {
        let len = raw_line.chars().count();
        if len == 0 {
            visual_lines += 1;
        } else {
            visual_lines += (len + chars_per_line - 1) / chars_per_line;
        }
        if visual_lines > max_lines {
            return true;
        }
    }
    visual_lines > max_lines
}

struct CachedRender {
    body_len: usize,
    body_hash: u64,
    completed: bool,
    last_parsed: Instant,
    blocks: Vec<ParsedMdBlock>,
}

struct CachedPlanEntry {
    body_hash: u64,
    last_used: Instant,
    prose: String,
    proposal: Option<WorkflowPlanProposal>,
}

/// Caches parsed Markdown blocks and extracted Codex `bridge-plan` proposals for completed messages,
/// and throttles streaming reparses so rapid token deltas never degrade desktop UI responsiveness.
pub struct MarkdownRenderCache {
    entries: HashMap<u64, CachedRender>,
    plan_cache: HashMap<(u64, usize, String), CachedPlanEntry>,
    plan_cache_hits: u64,
    plan_cache_misses: u64,
    stream_throttle: Duration,
}

impl Default for MarkdownRenderCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            plan_cache: HashMap::new(),
            plan_cache_hits: 0,
            plan_cache_misses: 0,
            stream_throttle: Duration::from_millis(90),
        }
    }
}

impl MarkdownRenderCache {
    /// Returns cached `(prose_without_fence, Option<WorkflowPlanProposal>)` for a completed Codex message (`Stage 4B AUD-13`),
    /// avoiding repeated `extract_plan_from_markdown` + filesystem canonicalization on every streaming token delta!
    pub fn get_or_extract_plan(
        &mut self,
        msg_id: u64,
        raw_body: &str,
        workspace_path: &str,
    ) -> (String, Option<WorkflowPlanProposal>) {
        let key = (msg_id, raw_body.len(), workspace_path.to_string());
        let hash = fnv1a_hash(raw_body.as_bytes());
        let now = Instant::now();

        if let Some(entry) = self.plan_cache.get_mut(&key) {
            if entry.body_hash == hash {
                entry.last_used = now;
                self.plan_cache_hits = self.plan_cache_hits.saturating_add(1);
                return (entry.prose.clone(), entry.proposal.clone());
            }
        }

        self.plan_cache_misses = self.plan_cache_misses.saturating_add(1);
        let (prose, proposal) = extract_plan_from_markdown(raw_body, workspace_path);
        self.plan_cache.insert(
            key,
            CachedPlanEntry {
                body_hash: hash,
                last_used: now,
                prose: prose.clone(),
                proposal: proposal.clone(),
            },
        );
        if self.plan_cache.len() > 400 {
            let oldest = self
                .plan_cache
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.plan_cache.remove(&k);
            }
        }
        (prose, proposal)
    }

    #[cfg(test)]
    pub fn plan_cache_stats(&self) -> (u64, u64, usize) {
        (
            self.plan_cache_hits,
            self.plan_cache_misses,
            self.plan_cache.len(),
        )
    }

    pub fn get_or_parse(
        &mut self,
        msg_id: u64,
        body: &str,
        streaming: bool,
    ) -> &[ParsedMdBlock] {
        let len = body.len();
        let hash = fnv1a_hash(body.as_bytes());
        let now = Instant::now();

        let needs_parse = match self.entries.get(&msg_id) {
            None => true,
            Some(c) => {
                if !streaming && c.completed && c.body_len == len && c.body_hash == hash {
                    false
                } else if !streaming && !c.completed {
                    // Transition from streaming -> completed ALWAYS triggers exact final parse!
                    true
                } else if streaming {
                    (c.body_len != len || c.body_hash != hash)
                        && (c.blocks.is_empty()
                            || now.duration_since(c.last_parsed) >= self.stream_throttle)
                } else {
                    c.body_len != len || c.body_hash != hash
                }
            }
        };

        if needs_parse {
            let blocks = parse_markdown_blocks(body);
            self.entries.insert(
                msg_id,
                CachedRender {
                    body_len: len,
                    body_hash: hash,
                    completed: !streaming,
                    last_parsed: now,
                    blocks,
                },
            );
            // Keep cache bounded cleanly
            if self.entries.len() > 400 {
                let oldest = self
                    .entries
                    .iter()
                    .min_by_key(|(_, v)| v.last_parsed)
                    .map(|(k, _)| *k);
                if let Some(k) = oldest {
                    self.entries.remove(&k);
                }
            }
        }

        &self.entries[&msg_id].blocks
    }
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_bold_lists_tables_code_links_and_vietnamese_cleanly() {
        let md = r#"## Đúng rồi.

Mình là **Gemini 4 Carbon** — đóng vai trò **Carbon** theo [AGENTS.md](file:///C:/Users/ADMIN/Videos/window-app/auto-vidisub/AGENTS.md).

### Phạm vi công việc chính
- **Khảo sát:** Đọc yêu cầu và hiện trạng mã nguồn.
- Thực thi và chạy `cargo test` sạch sẽ.

1. Kiểm tra diff
2. Báo cáo bằng chứng

| Mục | Giá trị | Trạng thái |
| --- | --- | --- |
| Dự án | VidiSub | Sẵn sàng |
| Slot | Carbon | Đã kết nối |

```toml
[agent.carbon]
model = "gemini-4-carbon"
effort = "low"
```

> Chỉ mở liên kết khi người dùng nhấp chuột.
"#;

        let blocks = parse_markdown_blocks(md);
        assert!(blocks.iter().any(|b| b.kind == "h2" && b.text == "Đúng rồi."));
        assert!(blocks.iter().any(|b| b.kind == "h3" && b.text == "Phạm vi công việc chính"));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "bullet" && b.lead_bold == "Khảo sát:" && b.text.contains("Đọc yêu cầu")));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "ordered" && b.prefix == "1." && b.text == "Kiểm tra diff"));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "table_header" && b.col1 == "Mục" && b.col2 == "Giá trị" && b.col3 == "Trạng thái"));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "table_row" && b.col1 == "Slot" && b.col2 == "Carbon"));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "code" && b.code_lang == "toml" && b.raw_code.contains("gemini-4-carbon")));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "link_row" && b.link_label == "AGENTS.md" && b.link_target.starts_with("file:///")));
        assert!(blocks.iter().any(|b| b.kind == "quote"));

        // Ensure NO raw Markdown bold markers leaked into visible text
        for b in &blocks {
            if b.kind != "code" {
                assert!(!b.text.contains("**"), "Raw ** leaked in {:?}", b);
                assert!(!b.text.contains("###"), "Raw ### leaked in {:?}", b);
            }
        }
    }

    #[test]
    fn neutralizes_untrusted_html_and_dangerous_link_schemes() {
        let md = r#"<script>alert('xss')</script>
Click [evil](javascript:alert(1)) or [cmd](cmd:calc) or [safe](https://example.com/docs)."#;

        let blocks = parse_markdown_blocks(md);
        assert!(!blocks.iter().any(|b| b.link_target.contains("javascript:")));
        assert!(!blocks.iter().any(|b| b.link_target.contains("cmd:")));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "link_row" && b.link_target == "https://example.com/docs"));

        assert!(matches!(
            validate_safe_link_target("javascript:alert(1)", "."),
            SafeLinkAction::Rejected(_)
        ));
        assert!(matches!(
            validate_safe_link_target("data:text/html,<script>", "."),
            SafeLinkAction::Rejected(_)
        ));
        assert!(matches!(
            validate_safe_link_target("https://example.com/docs", "."),
            SafeLinkAction::OpenExternalUrl(_)
        ));
    }

    #[test]
    fn handles_incomplete_streaming_markdown_gracefully() {
        let partial = "## Đang trả lời\n\nNội dung **chưa đóng\n\n```rust\nfn main() {";
        let blocks = parse_markdown_blocks(partial);
        assert!(blocks.iter().any(|b| b.kind == "h2"));
        assert!(blocks
            .iter()
            .any(|b| b.kind == "code" && b.code_lang == "rust" && b.raw_code.contains("fn main()")));
    }

    #[test]
    fn overflow_estimator_distinguishes_short_vs_long_wrapped_and_multiline_drafts() {
        // Short 1-line draft must NOT trigger overflow
        assert!(!estimate_text_overflows_box("Hello Carbon", 600.0, 12.5, 96.0));
        // 3 short lines fit inside 96px (~5 lines)
        assert!(!estimate_text_overflows_box("Line 1\nLine 2\nLine 3", 600.0, 12.5, 96.0));
        // 8 explicit lines MUST trigger overflow
        assert!(estimate_text_overflows_box(
            "1\n2\n3\n4\n5\n6\n7\n8",
            600.0,
            12.5,
            96.0
        ));
        // Single long line with NO newlines that wraps across >5 visual lines MUST trigger overflow
        let long_wrapped = "bridge-v2-word ".repeat(50);
        assert!(estimate_text_overflows_box(&long_wrapped, 500.0, 12.5, 96.0));
        // Narrower container triggers overflow sooner than wide container
        let medium = "test word ".repeat(22);
        assert!(!estimate_text_overflows_box(&medium, 900.0, 12.5, 96.0));
        assert!(estimate_text_overflows_box(&medium, 260.0, 12.5, 96.0));
    }

    #[test]
    fn def01_produces_typed_inline_runs_for_bold_italic_bold_italic_and_code() {
        let md = r#"This sentence has **bold word**, *italic word*, ***bold italic***, and `inline_code` plus Tiếng Việt có dấu.

- Bullet with **strong**, *em*, and `cargo test`.
1. Ordered with ***both*** and `main.rs`.

> Quote with **bold** and `config.toml`.

| Cột | Giá trị |
| --- | --- |
| **Tên** | `bridge-v2.exe` (*native*) |

Plain paragraph without any styling stays on the single-Text fast path."#;

        let blocks = parse_markdown_blocks(md);

        // Paragraph with mixed inline runs
        let p = blocks
            .iter()
            .find(|b| b.kind == "p" && b.text.contains("This sentence has"))
            .expect("styled paragraph");
        assert!(!p.runs.is_empty(), "styled paragraph must emit inline runs");
        assert!(p.runs.iter().any(|r| r.is_bold && !r.is_italic && !r.is_code && r.text.contains("bold")));
        assert!(p.runs.iter().any(|r| !r.is_bold && r.is_italic && !r.is_code && r.text.contains("italic")));
        assert!(p.runs.iter().any(|r| r.is_bold && r.is_italic && !r.is_code && r.text.contains("both") || (r.is_bold && r.is_italic && r.text.contains("bold"))));
        assert!(p.runs.iter().any(|r| r.is_code && r.text == "inline_code"));
        assert!(p.runs.iter().any(|r| r.text.contains("Việt")));

        // Bullet, ordered, quote, and table cell runs
        let bullet = blocks.iter().find(|b| b.kind == "bullet").expect("bullet");
        assert!(bullet.runs.iter().any(|r| r.is_code && r.text == "cargo test"));
        assert!(bullet.runs.iter().any(|r| r.is_italic && r.text.contains("em")));

        let ordered = blocks.iter().find(|b| b.kind == "ordered").expect("ordered");
        assert!(ordered.runs.iter().any(|r| r.is_bold && r.is_italic && r.text.contains("both")));
        assert!(ordered.runs.iter().any(|r| r.is_code && r.text == "main.rs"));

        let quote = blocks.iter().find(|b| b.kind == "quote").expect("quote");
        assert!(quote.runs.iter().any(|r| r.is_bold && r.text.contains("bold")));
        assert!(quote.runs.iter().any(|r| r.is_code && r.text == "config.toml"));

        let row = blocks.iter().find(|b| b.kind == "table_row").expect("table_row");
        assert!(row.col1_runs.iter().any(|r| r.is_bold && r.text == "Tên"));
        assert!(row.col2_runs.iter().any(|r| r.is_code && r.text == "bridge-v2.exe"));
        assert!(row.col2_runs.iter().any(|r| r.is_italic && r.text.contains("native")));

        // Plain-only paragraph uses fast path (runs empty -> single Text widget)
        let plain = blocks
            .iter()
            .find(|b| b.kind == "p" && b.text.contains("single-Text fast path"))
            .expect("plain paragraph");
        assert!(plain.runs.is_empty(), "plain paragraph must keep runs empty");
    }

    #[test]
    fn def02_preserves_windows_paths_verbatim_while_keeping_commonmark_escapes() {
        let paths = [
            r"C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge\v2\src\main.rs",
            r"C:\Users\ADMIN\.gemini\settings.json",
            r"C:\Projects\.git\config",
            r"C:\Projects\.agents\rules.md",
            r"C:\Projects\.future\bridge-v2\main.rs",
            r"C:\Program Files\Bridge V2\bridge-v2.exe",
            r"\\server\share\.config\settings.json",
            r".\src\main.rs",
            r"..\config\settings.json",
            r"C:\Dự án\.cấu hình\báo_cáo_tiếng_Việt.md",
        ];

        // 1) Prose paragraphs (both plain and mixed with inline styling)
        for p in &paths {
            let md = format!("Check path {} and **bold** plus `{}`.", p, p);
            let blocks = parse_markdown_blocks(&md);
            let para = blocks.iter().find(|b| b.kind == "p").expect("paragraph");
            let joined: String = para.runs.iter().map(|r| r.text.as_str()).collect();
            assert!(
                para.text.contains(p),
                "DEF-02 regression in plain text for `{}` -> got `{}`",
                p,
                para.text
            );
            assert!(
                joined.contains(p),
                "DEF-02 regression in inline runs for `{}` -> got `{}`",
                p,
                joined
            );
            assert!(
                para.runs.iter().any(|r| r.is_code && r.text == *p),
                "Inline code path corrupted for `{}`",
                p
            );
        }

        // 2) Fenced code block preserves Windows paths verbatim without doubling backslashes
        let fenced = "```text\nC:\\Projects\\.git\\config\n\\\\server\\share\\.config\\settings.json\n```";
        let code_blocks = parse_markdown_blocks(fenced);
        let cb = code_blocks.iter().find(|b| b.kind == "code").expect("code block");
        assert!(cb.raw_code.contains(r"C:\Projects\.git\config"));
        assert!(cb.raw_code.contains(r"\\server\share\.config\settings.json"));
        assert!(!cb.raw_code.contains(r"\\."));

        // 3) Legitimate CommonMark escapes outside recognized paths remain standard
        let escapes = r"Escaped \*stars\*, \# hash, and 1\. plain number stay literal.";
        let esc_blocks = parse_markdown_blocks(escapes);
        let ep = esc_blocks.iter().find(|b| b.kind == "p").expect("escape paragraph");
        assert!(ep.text.contains("*stars*"), "CommonMark \\* escape broken: {}", ep.text);
        assert!(ep.text.contains("# hash"), "CommonMark \\# escape broken: {}", ep.text);
        assert!(ep.text.contains("1. plain number"), "CommonMark \\. escape broken: {}", ep.text);
        assert!(ep.runs.is_empty(), "Escaped \\*stars\\* must NOT become italic");
    }
}
