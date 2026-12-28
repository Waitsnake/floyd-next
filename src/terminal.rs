//! Terminal rendering for Floyd's lightweight text markup.
//!
//! Supported tags: `<b>`, `<i>`, and `<u>`. Tags are always removed from plain
//! output; ANSI styling is emitted only when stdout is an interactive terminal.

const RESET: &str = "\x1b[0m";

fn codes(styles: &[&str]) -> String {
    if styles.is_empty() {
        return String::new();
    }
    let mut out = String::from("\x1b[");
    out.push_str(
        &styles
            .iter()
            .map(|s| match *s {
                "b" => "1",
                "i" => "3",
                "u" => "4",
                _ => "",
            })
            .collect::<Vec<_>>()
            .join(";"),
    );
    out.push('m');
    out
}

/// Convert Floyd markup to terminal ANSI sequences, or plain text when disabled.
/// Render Floyd output markers and inline styles for a terminal.
///
/// `^` is Floyd's explicit newline marker. When `ansi` is false, known style
/// tags are removed while unknown angle-bracket tokens are preserved.
pub fn render(input: &str, ansi: bool) -> String {
    let mut output = String::with_capacity(input.len() + 32);
    let mut styles: Vec<&str> = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        output.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            output.push_str(after);
            return output;
        };
        let tag = &after[1..end];
        let (style, closing) = match tag {
            "b" => (Some("b"), false),
            "/b" => (Some("b"), true),
            "i" => (Some("i"), false),
            "/i" => (Some("i"), true),
            "u" => (Some("u"), false),
            "/u" => (Some("u"), true),
            _ => (None, false),
        };
        if let Some(style) = style {
            if closing {
                if let Some(index) = styles.iter().rposition(|s| *s == style) {
                    styles.remove(index);
                }
            } else {
                styles.push(style);
            }
            if ansi {
                // Only reset when leaving an already active style. Emitting a
                // reset before the first style needlessly changes terminal state.
                if closing || styles.len() > 1 || (styles.is_empty() && !output.is_empty()) {
                    output.push_str(RESET);
                }
                output.push_str(&codes(&styles));
            }
        } else {
            output.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    output.push_str(rest);
    if ansi && !styles.is_empty() {
        output.push_str(RESET);
    }
    // Floyd uses ^ as its explicit output newline marker.
    output.replace('^', "\n")
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn strips_bold_and_italic_markup_for_plain_output() {
        assert_eq!(
            render("<b>Fett</b> und <i>kursiv</i>", false),
            "Fett und kursiv"
        );
    }

    #[test]
    fn emits_ansi_styles_and_resets_them() {
        assert_eq!(render("<b>Fett</b>", true), "\x1b[1mFett\x1b[0m");
        assert_eq!(render("<i>kursiv</i>", true), "\x1b[3mkursiv\x1b[0m");
    }

    #[test]
    fn restores_outer_style_after_nested_style() {
        assert_eq!(
            render("<b>fett <i>beides</i> fett</b>", true),
            "\x1b[1mfett \x1b[0m\x1b[1;3mbeides\x1b[0m\x1b[1m fett\x1b[0m"
        );
    }

    #[test]
    fn converts_floyd_newline_marker_to_terminal_newline() {
        assert_eq!(
            render("Erste Zeile^Zweite Zeile^", false),
            "Erste Zeile\nZweite Zeile\n"
        );
    }

    #[test]
    fn leaves_unknown_angle_bracket_tokens_untouched() {
        assert_eq!(render("<einen x> <b>Text</b>", false), "<einen x> Text");
    }
}
