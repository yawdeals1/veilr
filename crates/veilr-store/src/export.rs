//! Session export as Markdown or plain text (SES-007, F-MM-06).
//!
//! The file has, in order: the title and metadata (date, duration, status, engine),
//! the notes (or a line saying there are none), the AI exchanges when asked for, and
//! the full transcript. Echo segments (STT-011) are left out of the transcript: they
//! repeat what the other side said.
//!
//! Times of day are shown in the offset passed in (the machine's local time in the
//! app, UTC in tests); transcript times are `[mm:ss]` from the session start.

use time::UtcOffset;
use veilr_contract::{
    Channel, Exchange, ExchangeStatus, ExportFormat, Mode, SessionDetail, SessionStatus,
    SttEngineId, Tier,
};

use crate::clock::{human_date_time, parse_rfc3339};

/// Options for [`render`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOpts {
    /// Markdown or plain text.
    pub format: ExportFormat,
    /// Include the AI exchanges.
    pub include_exchanges: bool,
    /// Offset for times of day.
    pub offset: UtcOffset,
}

/// The file extension for a format, without the dot.
pub fn extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Markdown => "md",
        ExportFormat::Text => "txt",
    }
}

/// A file name for an export of `title`: characters Windows doesn't allow in names are
/// replaced, and the result is at most 80 characters plus the extension.
pub fn file_name(title: &str, format: ExportFormat) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let mut stem: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect();
    // Windows trims trailing dots and spaces, and reserves some device names.
    stem = stem.trim_end_matches(['.', ' ']).to_string();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "LPT1"];
    if stem.is_empty() || reserved.iter().any(|r| r.eq_ignore_ascii_case(&stem)) {
        stem = format!("Veilr session {stem}").trim().to_string();
    }
    format!("{stem}.{}", extension(format))
}

fn duration_text(ms: u64) -> String {
    let mins = ms / 60_000;
    if mins >= 60 {
        format!("{} h {:02} min", mins / 60, mins % 60)
    } else if mins >= 1 {
        format!("{mins} min")
    } else {
        format!("{} s", ms / 1000)
    }
}

fn status_text(s: SessionStatus) -> &'static str {
    match s {
        SessionStatus::Active => "In progress",
        SessionStatus::Ended => "Ended",
        SessionStatus::Recovered => "Recovered after an interruption",
    }
}

fn engine_text(e: SttEngineId) -> &'static str {
    match e {
        SttEngineId::WhisperLocal => "Local (whisper)",
        SttEngineId::Deepgram => "Deepgram",
        SttEngineId::OpenAi => "OpenAI",
        SttEngineId::Groq => "Groq",
        SttEngineId::Gemini => "Gemini",
    }
}

fn mode_text(m: Mode) -> &'static str {
    match m {
        Mode::Say => "What should I say?",
        Mode::Assist => "Smart assist",
        Mode::Ask => "Ask",
        Mode::Recap => "Recap",
        Mode::Code => "Coding help",
        Mode::FollowUp => "Follow-up",
        Mode::Notes => "Notes",
    }
}

fn tier_text(t: Tier) -> &'static str {
    match t {
        Tier::Fast => "Fast",
        Tier::Smart => "Smart",
    }
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn time_of_day(rfc3339: &str, offset: UtcOffset) -> String {
    parse_rfc3339(rfc3339).map_or_else(|| rfc3339.to_string(), |t| human_date_time(t, offset))
}

/// Notes Markdown with every heading one level deeper, so it sits under "Notes".
fn demote_headings(md: &str) -> String {
    md.trim()
        .lines()
        .map(|l| {
            if l.starts_with('#') {
                format!("#{l}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Notes Markdown as plain text: heading marks and bold markers removed.
fn plain(md: &str) -> String {
    md.trim()
        .lines()
        .map(|l| {
            let l = if l.starts_with('#') {
                l.trim_start_matches('#').trim_start().to_uppercase()
            } else {
                l.to_string()
            };
            l.replace("**", "")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn exchange_heading(e: &Exchange, offset: UtcOffset) -> String {
    let mut h = format!(
        "{} · {} · {} · {}",
        time_of_day(&e.created_at, offset),
        mode_text(e.mode),
        tier_text(e.tier),
        e.model
    );
    match e.status {
        ExchangeStatus::Done => {}
        ExchangeStatus::Cancelled => h.push_str(" (cancelled)"),
        ExchangeStatus::Error => h.push_str(" (failed)"),
    }
    h
}

/// Renders a session for export.
pub fn render(d: &SessionDetail, opts: RenderOpts) -> String {
    let md = opts.format == ExportFormat::Markdown;
    let s = &d.summary;
    let mut out = String::new();
    let heading = |out: &mut String, text: &str, level: usize| {
        if md {
            out.push_str(&format!("{} {text}\n\n", "#".repeat(level)));
        } else {
            let underline = if level == 1 { '=' } else { '-' };
            out.push_str(&format!(
                "{text}\n{}\n\n",
                underline.to_string().repeat(text.chars().count())
            ));
        }
    };

    // Title and metadata.
    heading(&mut out, &s.title, 1);
    let meta = [
        ("Date", time_of_day(&s.started_at, opts.offset)),
        ("Duration", duration_text(s.duration_ms)),
        ("Status", status_text(s.status).to_string()),
        ("Transcription", engine_text(s.stt_engine).to_string()),
    ];
    for (k, v) in meta {
        if md {
            out.push_str(&format!("- **{k}:** {v}\n"));
        } else {
            out.push_str(&format!("{k}: {v}\n"));
        }
    }
    out.push('\n');

    // Notes.
    heading(&mut out, "Notes", 2);
    match &d.notes {
        Some(n) => {
            out.push_str(&if md {
                demote_headings(&n.markdown)
            } else {
                plain(&n.markdown)
            });
            out.push_str("\n\n");
        }
        None => out.push_str("No notes were generated for this session.\n\n"),
    }

    // AI exchanges.
    if opts.include_exchanges {
        heading(&mut out, "AI exchanges", 2);
        if d.exchanges.is_empty() {
            out.push_str("No AI requests were made in this session.\n\n");
        }
        for e in &d.exchanges {
            let h = exchange_heading(e, opts.offset);
            if md {
                out.push_str(&format!("### {h}\n\n"));
            } else {
                out.push_str(&format!("[{h}]\n"));
            }
            if let Some(q) = e.user_text.as_deref().filter(|q| !q.trim().is_empty()) {
                if md {
                    out.push_str(&format!("**You asked:** {}\n\n", q.trim()));
                } else {
                    out.push_str(&format!("You asked: {}\n", q.trim()));
                }
            }
            let answer = e.response_text.trim();
            if answer.is_empty() {
                out.push_str("(No answer.)\n\n");
            } else if md {
                out.push_str(answer);
                out.push_str("\n\n");
            } else {
                out.push_str(&plain(answer));
                out.push_str("\n\n");
            }
        }
    }

    // Transcript.
    heading(&mut out, "Transcript", 2);
    let lines: Vec<_> = d.segments.iter().filter(|g| !g.is_echo).collect();
    if lines.is_empty() {
        out.push_str("Nothing was transcribed in this session.\n");
    }
    for g in lines {
        let who = match g.channel {
            Channel::You => "You",
            Channel::Them => "Them",
        };
        let t = clock(g.t_start_ms);
        if md {
            out.push_str(&format!("**[{t}] {who}:** {}\n\n", g.text.trim()));
        } else {
            out.push_str(&format!("[{t}] {who}: {}\n", g.text.trim()));
        }
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_on_windows() {
        assert_eq!(
            file_name("Budget: Q3 / Q4?", ExportFormat::Markdown),
            "Budget Q3 Q4.md"
        );
        assert_eq!(
            file_name("  ...  ", ExportFormat::Text),
            "Veilr session.txt"
        );
        assert_eq!(
            file_name("con", ExportFormat::Text),
            "Veilr session con.txt"
        );
        assert_eq!(
            file_name(&"x".repeat(200), ExportFormat::Markdown).len(),
            80 + 3
        );
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(42_000), "42 s");
        assert_eq!(duration_text(5 * 60_000 + 10), "5 min");
        assert_eq!(duration_text(62 * 60_000), "1 h 02 min");
    }
}
