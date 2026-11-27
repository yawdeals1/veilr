//! The optional vision check offered by "Test connection" (OCG-009).
//!
//! OpenCode Go's model list doesn't say which models accept images, so every Go model
//! starts with `vision: false`. The check sends a 64×64 solid red PNG (132 bytes, built
//! in, never read from or written to disk) and asks for its colour. A model that answers
//! "red" can see images; anything else, including an error, means it can't.

use crate::{ChatMessage, ChatRequest, ContentPart};

/// A 64×64 solid red (`#FF0000`) PNG.
pub const TEST_IMAGE_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x40, 0x08, 0x02, 0x00, 0x00, 0x00, 0x25, 0x0b, 0xe6,
    0x89, 0x00, 0x00, 0x00, 0x4b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0xed, 0xcf, 0x41, 0x09, 0x00,
    0x00, 0x08, 0x00, 0xb1, 0xeb, 0x5f, 0x5a, 0x23, 0xf8, 0x16, 0x06, 0x2b, 0xb0, 0xa6, 0x5e, 0x4b,
    0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40,
    0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40,
    0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0x40, 0xe0,
    0xb2, 0xa9, 0xdc, 0xf0, 0xe2, 0x60, 0xe8, 0xb9, 0xf7, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The question sent with the image.
pub const PROMPT: &str =
    "What single colour fills this image? Answer with one lowercase word, nothing else.";

/// Output cap for the check (reasoning models may need some room before answering).
const MAX_TOKENS: u32 = 64;

/// The request for `model`.
pub fn check_request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.to_owned(),
        system: String::new(),
        messages: vec![ChatMessage::user(PROMPT)
            .with_part(ContentPart::image("image/png", TEST_IMAGE_PNG.to_vec()))],
        max_output_tokens: MAX_TOKENS,
        temperature: None,
        conversation_id: None,
    }
}

/// Whether `answer` names the colour: the word "red" appears and no other colour does,
/// so "I can't see images" or a guess list doesn't pass.
pub fn answer_is_correct(answer: &str) -> bool {
    let lower = answer.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    const OTHERS: &[&str] = &[
        "blue", "green", "yellow", "black", "white", "orange", "purple", "pink", "grey", "gray",
        "brown",
    ];
    words.contains(&"red") && !words.iter().any(|w| OTHERS.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_image_is_a_png() {
        assert!(TEST_IMAGE_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(TEST_IMAGE_PNG.ends_with(b"IEND\xae\x42\x60\x82"));
        assert!(check_request("m").messages[0].has_image());
    }

    #[test]
    fn answers() {
        for ok in ["red", "Red.", " RED\n", "The colour is red."] {
            assert!(answer_is_correct(ok), "{ok}");
        }
        for bad in [
            "",
            "I can't see images.",
            "blue",
            "red or orange",
            "reddish",
            "I don't have access to an image",
        ] {
            assert!(!answer_is_correct(bad), "{bad}");
        }
    }
}
