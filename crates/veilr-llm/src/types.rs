//! Provider-neutral request and response types (SRS §4.10.1).

use std::fmt;
use std::sync::Arc;

use base64::Engine as _;

/// Identifies one configured provider: the `ProviderConfig::id` from settings, for example
/// `openai` or `openai_compat:ollama`. Also the Credential Manager account name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProviderId(pub String);

impl ProviderId {
    /// Creates an id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The user (transcript, screen, question).
    User,
    /// A previous model answer (follow-ups, MOD-006).
    Assistant,
}

/// One piece of message content.
#[derive(Clone, PartialEq, Eq)]
pub enum ContentPart {
    /// Plain text.
    Text(String),
    /// An encoded image held in memory only (SCR-004).
    Image {
        /// MIME type, for example `image/jpeg`.
        mime: String,
        /// Encoded bytes. Shared so retries don't copy screenshots.
        data: Arc<[u8]>,
    },
}

impl ContentPart {
    /// Text part.
    pub fn text(t: impl Into<String>) -> Self {
        Self::Text(t.into())
    }

    /// Image part.
    pub fn image(mime: impl Into<String>, data: impl Into<Arc<[u8]>>) -> Self {
        Self::Image {
            mime: mime.into(),
            data: data.into(),
        }
    }

    /// Base64 of the image bytes, or `None` for text.
    pub(crate) fn image_base64(&self) -> Option<(&str, String)> {
        match self {
            Self::Image { mime, data } => Some((
                mime.as_str(),
                base64::engine::general_purpose::STANDARD.encode(data),
            )),
            Self::Text(_) => None,
        }
    }
}

impl fmt::Debug for ContentPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never dump transcript text or pixels into logs.
        match self {
            Self::Text(t) => write!(f, "Text(<{} chars>)", t.chars().count()),
            Self::Image { mime, data } => write!(f, "Image({mime}, <{} bytes>)", data.len()),
        }
    }
}

/// One chat message: role plus parts (text and images).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    /// Author.
    pub role: Role,
    /// Content, in order.
    pub parts: Vec<ContentPart>,
}

impl ChatMessage {
    /// A user message with a single text part.
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            parts: vec![ContentPart::text(text)],
        }
    }

    /// An assistant message with a single text part.
    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            parts: vec![ContentPart::text(text)],
        }
    }

    /// Appends a part (builder style).
    pub fn with_part(mut self, part: ContentPart) -> Self {
        self.parts.push(part);
        self
    }

    /// Whether any part is an image.
    pub fn has_image(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, ContentPart::Image { .. }))
    }
}

/// A chat request, independent of provider.
#[derive(Clone, PartialEq)]
pub struct ChatRequest {
    /// Model id sent to the API.
    pub model: String,
    /// System prompt; empty means none.
    pub system: String,
    /// Conversation, oldest first.
    pub messages: Vec<ChatMessage>,
    /// Output token cap.
    pub max_output_tokens: u32,
    /// Sampling temperature; `None` uses the provider default.
    pub temperature: Option<f32>,
    /// Stable id for this conversation: the AI thread id for follow-ups, otherwise the
    /// Veilr session id; `None` outside a session. OpenCode Go sends it as
    /// `x-opencode-session` (OCG-005); other providers ignore it.
    pub conversation_id: Option<String>,
}

impl fmt::Debug for ChatRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The system prompt and messages may hold transcript and personal context.
        f.debug_struct("ChatRequest")
            .field("model", &self.model)
            .field("system", &format_args!("<{} chars>", self.system.len()))
            .field("messages", &self.messages)
            .field("max_output_tokens", &self.max_output_tokens)
            .field("temperature", &self.temperature)
            .field("conversation_id", &self.conversation_id)
            .finish()
    }
}

/// One streamed event from a provider (LLM-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatDelta {
    /// A chunk of answer text, emitted as soon as it arrives.
    Text(String),
    /// Token counts, when the provider reports them.
    Usage {
        /// Prompt tokens.
        input_tokens: u32,
        /// Generated tokens.
        output_tokens: u32,
    },
    /// The primary provider hit a limit before answering, and the request was re-sent
    /// once to another provider (OCG-008). Emitted before that provider's first text so
    /// the UI can tell the user.
    FellBack {
        /// Display name of the provider that hit its limit.
        from: String,
        /// Display name of the provider now answering.
        to: String,
        /// Model now answering.
        model: String,
    },
    /// The answer is complete. Always the last item of a successful stream.
    Done,
}
