//! Strongly typed identifiers. All are UUIDs (v7, so they sort by creation time).

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, TS)]
        #[ts(export)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Creates a new, time-ordered (UUID v7) identifier.
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id_type!(
    /// Identifies one recording session.
    SessionId
);
id_type!(
    /// Identifies one transcript segment.
    SegmentId
);
id_type!(
    /// Identifies one AI request (one streamed response).
    RequestId
);
id_type!(
    /// Identifies an AI conversation thread (a response plus its follow-ups).
    ThreadId
);
id_type!(
    /// Identifies a personal-context document (profile, résumé or reference doc).
    DocId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_serialise_as_plain_strings() {
        let id = SessionId::new();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{}\"", id.0));
        let back: SessionId = serde_json::from_str(&json).unwrap();
        assert_eq!(back, id);
    }

    #[test]
    fn ids_are_time_ordered() {
        let a = RequestId::new();
        let b = RequestId::new();
        assert!(a <= b);
    }
}
