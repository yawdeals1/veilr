//! Prompt templates (CTX-006, CTX-007, PRD-3).
//!
//! The templates are Markdown files in `crates/veilr-context/prompts/`, embedded at
//! compile time with `include_str!` (the SRS names `src-tauri/src/context/prompts/`;
//! `plan.md` moved the context builder into this crate). Every system prompt is
//! `base.md` (shared rules: how to read the transcript, untrusted input, answer style)
//! followed by the template for the task.
//!
//! Templates use `{{name}}` placeholders, filled from [`PromptVars`]. User overrides of
//! the templates (F-AI-10) are P2 and not implemented yet.
//!
//! Output formats (CTX-007): Say gives 1 to 3 ready-to-speak sentences then optional
//! bullet facts (PRD-3); Assist gives direct help with the screen; Recap is a bullet
//! summary; Code uses "Problem", "Approach", "Code", "Complexity", "Edge cases"; Notes
//! uses "Summary", "Key points", "Decisions", "Action items", "Follow-ups".

use veilr_contract::Mode;

const BASE: &str = include_str!("../prompts/base.md");
const SAY: &str = include_str!("../prompts/say.md");
const ASSIST: &str = include_str!("../prompts/assist.md");
const ASK: &str = include_str!("../prompts/ask.md");
const RECAP: &str = include_str!("../prompts/recap.md");
const CODE: &str = include_str!("../prompts/code.md");
const NOTES: &str = include_str!("../prompts/notes.md");
const FOLLOW_UP: &str = include_str!("../prompts/follow_up.md");
const ROLLING_SUMMARY: &str = include_str!("../prompts/rolling_summary.md");
const TITLE: &str = include_str!("../prompts/title.md");

/// Which prompt to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromptKind {
    /// An assistance mode (MOD-001..006).
    Mode(Mode),
    /// A summary of one part of a long session (CTX-004).
    RollingSummary,
    /// A suggested session title (SES-004).
    Title,
}

impl PromptKind {
    /// Every prompt kind, for tests and tooling.
    pub const ALL: [PromptKind; 9] = [
        PromptKind::Mode(Mode::Say),
        PromptKind::Mode(Mode::Assist),
        PromptKind::Mode(Mode::Ask),
        PromptKind::Mode(Mode::Recap),
        PromptKind::Mode(Mode::Code),
        PromptKind::Mode(Mode::Notes),
        PromptKind::Mode(Mode::FollowUp),
        PromptKind::RollingSummary,
        PromptKind::Title,
    ];

    /// A short stable name (`say`, `rolling_summary`), as in the template file name.
    pub fn name(self) -> &'static str {
        match self {
            PromptKind::Mode(Mode::Say) => "say",
            PromptKind::Mode(Mode::Assist) => "assist",
            PromptKind::Mode(Mode::Ask) => "ask",
            PromptKind::Mode(Mode::Recap) => "recap",
            PromptKind::Mode(Mode::Code) => "code",
            PromptKind::Mode(Mode::Notes) => "notes",
            PromptKind::Mode(Mode::FollowUp) => "follow_up",
            PromptKind::RollingSummary => "rolling_summary",
            PromptKind::Title => "title",
        }
    }

    /// The raw task template, before placeholders are filled.
    pub fn template(self) -> &'static str {
        match self {
            PromptKind::Mode(Mode::Say) => SAY,
            PromptKind::Mode(Mode::Assist) => ASSIST,
            PromptKind::Mode(Mode::Ask) => ASK,
            PromptKind::Mode(Mode::Recap) => RECAP,
            PromptKind::Mode(Mode::Code) => CODE,
            PromptKind::Mode(Mode::Notes) => NOTES,
            PromptKind::Mode(Mode::FollowUp) => FOLLOW_UP,
            PromptKind::RollingSummary => ROLLING_SUMMARY,
            PromptKind::Title => TITLE,
        }
    }
}

impl From<Mode> for PromptKind {
    fn from(m: Mode) -> Self {
        PromptKind::Mode(m)
    }
}

/// Values for template placeholders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptVars {
    /// Preferred language for Code answers (`{{coding_language}}`, MOD-005).
    pub coding_language: String,
}

impl Default for PromptVars {
    fn default() -> Self {
        Self {
            coding_language: "Python".into(),
        }
    }
}

impl PromptVars {
    fn get(&self, name: &str) -> Option<&str> {
        match name {
            "coding_language" => Some(self.coding_language.trim()).filter(|s| !s.is_empty()),
            _ => None,
        }
    }
}

/// The full system prompt for `kind`: shared rules, then the task.
pub fn system_prompt(kind: PromptKind, vars: &PromptVars) -> String {
    let mut out = String::with_capacity(BASE.len() + kind.template().len() + 2);
    out.push_str(BASE.trim_end());
    out.push_str("\n\n");
    out.push_str(&render(kind.template(), vars));
    out.trim_end().to_string()
}

/// Fills `{{name}}` placeholders. Unknown or empty values fall back to a neutral
/// phrase so a prompt never shows raw braces to the model.
pub fn render(template: &str, vars: &PromptVars) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let name = after[..end].trim();
                out.push_str(vars.get(name).unwrap_or("the most suitable language"));
                rest = &after[end + 2..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prompt_starts_with_the_shared_rules_and_has_no_placeholders_left() {
        for kind in PromptKind::ALL {
            let p = system_prompt(kind, &PromptVars::default());
            assert!(p.starts_with("You are Veilr"), "{}", kind.name());
            assert!(!p.contains("{{"), "{}", kind.name());
            assert!(!p.contains("}}"), "{}", kind.name());
        }
    }

    #[test]
    fn code_prompt_uses_the_preferred_language() {
        let vars = PromptVars {
            coding_language: "Rust".into(),
        };
        let p = system_prompt(PromptKind::Mode(Mode::Code), &vars);
        assert!(p.contains("Write code in Rust"));
        let blank = PromptVars {
            coding_language: "  ".into(),
        };
        let p = system_prompt(PromptKind::Mode(Mode::Code), &blank);
        assert!(p.contains("Write code in the most suitable language"));
    }

    #[test]
    fn output_formats_match_ctx_007() {
        let p = |m| system_prompt(PromptKind::Mode(m), &PromptVars::default());
        assert!(p(Mode::Say).contains("1 to 3 short sentences"));
        for h in ["Problem", "Approach", "Code", "Complexity", "Edge cases"] {
            assert!(p(Mode::Code).contains(&format!("## {h}\n")), "{h}");
        }
        for h in [
            "Summary",
            "Key points",
            "Decisions",
            "Action items",
            "Follow-ups",
        ] {
            assert!(p(Mode::Notes).contains(&format!("## {h}\n")), "{h}");
        }
        assert!(p(Mode::Recap).contains("bullet list"));
    }

    #[test]
    fn render_handles_unknown_and_unclosed_placeholders() {
        let v = PromptVars::default();
        assert_eq!(render("a {{nope}} b", &v), "a the most suitable language b");
        assert_eq!(render("a {{coding_language", &v), "a {{coding_language");
        assert_eq!(render("no braces", &v), "no braces");
    }

    #[test]
    fn snapshots_of_every_system_prompt() {
        let vars = PromptVars {
            coding_language: "TypeScript".into(),
        };
        for kind in PromptKind::ALL {
            insta::assert_snapshot!(
                format!("system_{}", kind.name()),
                system_prompt(kind, &vars)
            );
        }
    }
}
