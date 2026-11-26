//! Shared contract between Veilr's two build tracks.
//!
//! **Frozen (Phase 0).** Every type and trait that crosses the line between
//! Track A (Native & Shell) and Track B (Intelligence & Data) lives here. Changes follow
//! the contract-change rule in `plan.md` §4.3: additive changes in their own commit,
//! breaking changes only with the maintainer's approval.
//!
//! # Serialisation conventions
//!
//! - Struct fields are `camelCase` on the wire (IPC and settings JSON).
//! - Unit enum variants are `snake_case` strings (`"you"`, `"follow_up"`, `"invalid_key"`).
//! - Tagged enums (`ResponseEvent`, `UserAction`, ...) use a `type` field.
//! - Timestamps are RFC 3339 strings; durations and offsets are integer milliseconds.
//!
//! TypeScript bindings are generated into `src/lib/bindings/` by `cargo test -p veilr-contract`.
//!
//! # Features
//!
//! - `mock`: in-memory and scripted implementations of every service trait ([`mock`]).

pub mod ai;
pub mod audio;
pub mod dto;
pub mod errors;
pub mod events;
pub mod ids;
pub mod redact;
pub mod screen;
pub mod settings;
pub mod stt;
pub mod traits;
pub mod transcript;

#[cfg(feature = "mock")]
pub mod mock;

pub use ai::*;
pub use audio::*;
pub use dto::*;
pub use errors::*;
pub use events::*;
pub use ids::*;
pub use screen::*;
pub use settings::*;
pub use stt::*;
pub use traits::*;
pub use transcript::*;
