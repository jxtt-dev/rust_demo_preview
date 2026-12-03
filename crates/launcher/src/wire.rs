//! Wire names exchanged with the launcher page.

/// Trim baseline style, shared with the core crate.
pub(crate) use demo_parser_core::trim::TrimStyle;

/// Extraction output kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtractKind {
    /// Chat lines, written as `<stem>-chat.jsonl`.
    Chat,
    /// Player catalog, written as one `<stem>-players.json` document.
    Players,
}

impl ExtractKind {
    /// Parse the wire name used by the frontend.
    #[must_use]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "chat" => Some(Self::Chat),
            "players" => Some(Self::Players),
            _ => None,
        }
    }
}

/// Folder chosen in a browse dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderKind {
    /// Folder that holds demo files.
    Demo,
    /// Folder that receives output files.
    Output,
}

impl FolderKind {
    /// Parse the wire name used by the frontend.
    #[must_use]
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "demo" => Some(Self::Demo),
            "output" => Some(Self::Output),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ExtractKind, FolderKind, TrimStyle};

    #[test]
    fn trim_style_names_round_trip() {
        for style in [TrimStyle::Synthetic, TrimStyle::Simple] {
            assert_eq!(TrimStyle::from_name(style.as_str()), Some(style));
        }
    }

    #[test]
    fn page_wire_values_parse() {
        assert_eq!(ExtractKind::from_name("chat"), Some(ExtractKind::Chat));
        assert_eq!(
            ExtractKind::from_name("players"),
            Some(ExtractKind::Players)
        );
        assert_eq!(FolderKind::from_name("demo"), Some(FolderKind::Demo));
        assert_eq!(FolderKind::from_name("output"), Some(FolderKind::Output));
        assert_eq!(ExtractKind::from_name("players2"), None);
        assert_eq!(FolderKind::from_name("demos"), None);
        assert_eq!(TrimStyle::from_name("Synthetic"), None);
    }
}
