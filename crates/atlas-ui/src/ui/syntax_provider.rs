use anyhow::Result;
use gpui::{App, Task, Window};
use gpui_component::highlighter::HighlightTheme;
use gpui_component::input::{DocumentRangeSemanticTokensProvider, Rope, RopeExt};
use gpui_component::ThemeMode;
use lsp_types::{SemanticToken, SemanticTokenType, SemanticTokens, SemanticTokensLegend};
use std::ops::Range;
use std::sync::Arc;

/// Xcode's colours, on light and on dark paper, under the names the provider gives to tokens.
const COLORS: [(&str, [&str; 2]); 9] = [
    ("keyword", ["#9B2393", "#FC5FA3"]),
    ("type", ["#0B4F79", "#5DD8FF"]),
    ("string", ["#C41A16", "#FC6A5D"]),
    ("number", ["#1C00CF", "#D0BF69"]),
    ("comment", ["#5D6C79", "#8A99A6"]),
    ("preproc", ["#643820", "#FD8F3F"]),
    ("attribute", ["#815F03", "#D9A441"]),
    (ADDED, ["#1D7A3A", "#67C07B"]),
    (REMOVED, ["#C41A16", "#FC6A5D"]),
];
/// Lines a patch adds and removes. A theme has no word for them: these are the names whose
/// colours come closest in the themes people write.
const ADDED: &str = "string.regex";
const REMOVED: &str = "variable.special";

/// Colours of code for a theme that names none.
pub(crate) fn code_colors(mode: ThemeMode) -> Arc<HighlightTheme> {
    let dark = mode.is_dark();
    let base = if dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    let colors: serde_json::Map<_, _> = COLORS
        .iter()
        .map(|(name, color)| {
            let color = serde_json::json!({ "color": color[usize::from(dark)] });
            ((*name).to_string(), color)
        })
        .collect();
    match serde_json::from_value(colors.into()) {
        Ok(syntax) => {
            let mut theme = (*base).clone();
            theme.style.syntax = syntax;
            Arc::new(theme)
        }
        Err(_) => base,
    }
}

pub struct AtlasSyntaxTokensProvider {
    ext: String,
}

impl AtlasSyntaxTokensProvider {
    pub fn new(ext: impl Into<String>) -> Self {
        Self { ext: ext.into() }
    }
}

impl DocumentRangeSemanticTokensProvider for AtlasSyntaxTokensProvider {
    fn legend(&self) -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: vec![
                SemanticTokenType::KEYWORD,          // 0: keyword
                SemanticTokenType::TYPE,             // 1: type
                SemanticTokenType::STRING,           // 2: string
                SemanticTokenType::NUMBER,           // 3: number
                SemanticTokenType::COMMENT,          // 4: comment
                SemanticTokenType::new("preproc"),   // 5: preproc
                SemanticTokenType::OPERATOR,         // 6: operator
                SemanticTokenType::VARIABLE,         // 7: variable
                SemanticTokenType::new(ADDED),       // 8
                SemanticTokenType::new(REMOVED),     // 9
                SemanticTokenType::new("attribute"), // 10
            ],
            token_modifiers: vec![],
        }
    }

    fn semantic_tokens(
        &self,
        text: &Rope,
        _range: Range<usize>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<Result<SemanticTokens>> {
        Task::ready(Ok(SemanticTokens {
            result_id: None,
            data: self.tokens(text),
        }))
    }
}

impl AtlasSyntaxTokensProvider {
    fn tokens(&self, text: &Rope) -> Vec<SemanticToken> {
        let mut data = Vec::new();
        let mut in_block_comment = false;
        let mut prev_line = 0u32;
        let mut prev_col = 0u32;
        let mut first = true;

        for (line_idx, line) in text.iter_lines().enumerate() {
            let line_u32 = line_idx as u32;
            let line_str = line.to_string();
            let clean_line = line_str.trim_end_matches(&['\r', '\n'][..]);
            let tokens = atlas_core::fs::preview::syntax::tokenize_line(
                clean_line,
                &self.ext,
                &mut in_block_comment,
            );
            // The editor counts in characters what the tokens count in bytes.
            let length = |bytes: Range<usize>| {
                let bytes = clean_line.as_bytes().get(bytes).unwrap_or_default();
                bytes.iter().filter(|byte| **byte & 0xC0 != 0x80).count() as u32
            };
            let (mut at, mut col_start) = (0, 0);

            for tok in tokens {
                // Plain identifiers keep the editor foreground; the theme's
                // `variable` color is nearly invisible on dark surfaces.
                if matches!(
                    tok.kind,
                    atlas_core::fs::preview::syntax::TokenKind::Whitespace
                        | atlas_core::fs::preview::syntax::TokenKind::Identifier
                ) {
                    continue;
                }

                let token_type = match tok.kind {
                    atlas_core::fs::preview::syntax::TokenKind::Keyword
                    | atlas_core::fs::preview::syntax::TokenKind::DiffHeader => 0,
                    atlas_core::fs::preview::syntax::TokenKind::Type => 1,
                    atlas_core::fs::preview::syntax::TokenKind::String => 2,
                    atlas_core::fs::preview::syntax::TokenKind::Number => 3,
                    atlas_core::fs::preview::syntax::TokenKind::Comment
                    | atlas_core::fs::preview::syntax::TokenKind::LogInfo => 4,
                    atlas_core::fs::preview::syntax::TokenKind::Preprocessor => 5,
                    atlas_core::fs::preview::syntax::TokenKind::DiffAdd => 8,
                    atlas_core::fs::preview::syntax::TokenKind::DiffRemove
                    | atlas_core::fs::preview::syntax::TokenKind::LogError => 9,
                    atlas_core::fs::preview::syntax::TokenKind::LogWarn => 10,
                    atlas_core::fs::preview::syntax::TokenKind::Symbol => 6,
                    atlas_core::fs::preview::syntax::TokenKind::Identifier => 7,
                    _ => 7,
                };

                col_start += length(at..tok.range.start);
                at = tok.range.start;
                let length = length(tok.range);
                if length == 0 {
                    continue;
                }

                let (delta_line, delta_start) = if first {
                    first = false;
                    (line_u32, col_start)
                } else if line_u32 > prev_line {
                    (line_u32 - prev_line, col_start)
                } else {
                    (0, col_start.saturating_sub(prev_col))
                };

                prev_line = line_u32;
                prev_col = col_start;

                data.push(SemanticToken {
                    delta_line,
                    delta_start,
                    length,
                    token_type,
                    token_modifiers_bitset: 0,
                });
            }
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_token_has_a_colour_on_both_papers() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = code_colors(mode);
            for (name, _) in COLORS {
                let style = theme.style(name);
                assert!(style.is_some_and(|style| style.color.is_some()), "{name}");
            }
        }
        assert_ne!(
            code_colors(ThemeMode::Light).style("keyword"),
            code_colors(ThemeMode::Dark).style("keyword")
        );
    }

    #[test]
    fn colours_stay_on_their_words_after_an_accent() {
        let places = |line: &str| {
            let tokens = AtlasSyntaxTokensProvider::new("py").tokens(&Rope::from(line));
            let mut column = 0;
            let places = tokens.iter().map(|token| {
                column += token.delta_start;
                (column, token.length, token.token_type)
            });
            places.collect::<Vec<_>>()
        };
        let plain = places("x = \"ete\"  # note, ete");
        assert!(plain.len() > 1);
        assert_eq!(places("x = \"été\"  # note, été"), plain);
    }
}
