//! Syntax highlighting for file bodies shown in the detail tabs and the file
//! browser. syntect picks the grammar from the file name (or shebang line)
//! and we map its colors onto ratatui spans.

use std::sync::{Mutex, OnceLock};

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

// Grammar loading takes ~100ms, so both sets are built once and kept.
fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    static T: OnceLock<Theme> = OnceLock::new();
    T.get_or_init(|| {
        let mut ts = ThemeSet::load_defaults();
        ts.themes.remove("base16-ocean.dark").expect("bundled theme")
    })
}

fn syntax_for(name: &str, body: &str) -> Option<&'static SyntaxReference> {
    let ss = syntaxes();
    let base = name.rsplit('/').next().unwrap_or(name);
    let ext = base.rsplit('.').next().unwrap_or("");
    ss.find_syntax_by_extension(ext)
        .or_else(|| ss.find_syntax_by_token(base))
        .or_else(|| {
            body.lines()
                .next()
                .and_then(|l| ss.find_syntax_by_first_line(l))
        })
}

fn plain(body: &str, indent: &str) -> Vec<Line<'static>> {
    body.lines()
        .map(|l| {
            Line::from(Span::styled(
                format!("{indent}{l}"),
                Style::new().fg(crate::ui::WHITE),
            ))
        })
        .collect()
}

/// Highlight `body` as the language its file `name` suggests, prefixing every
/// line with `indent`. Falls back to plain white when no grammar matches.
pub fn highlight(name: &str, body: &str, indent: &str) -> Vec<Line<'static>> {
    // Anything huge would make every redraw pay the parse; show it plain.
    if body.len() > 256 * 1024 {
        return plain(body, indent);
    }
    // draw() runs a few times a second and a tab can show several files at
    // once, so memoise per file. Cleared wholesale if it ever grows large.
    type Cache = std::collections::HashMap<(String, String), (u64, Vec<Line<'static>>)>;
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let body_key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        body.hash(&mut h);
        h.finish()
    };
    let cache_key = (name.to_string(), indent.to_string());
    if let Some(cache) = CACHE.lock().unwrap().as_ref() {
        if let Some((k, lines)) = cache.get(&cache_key) {
            if *k == body_key {
                return lines.clone();
            }
        }
    }

    let Some(syntax) = syntax_for(name, body) else {
        return plain(body, indent);
    };
    let mut hl = HighlightLines::new(syntax, theme());
    let mut out = Vec::new();
    for line in LinesWithEndings::from(body) {
        let mut spans = vec![Span::raw(indent.to_string())];
        match hl.highlight_line(line, syntaxes()) {
            Ok(regions) => {
                for (style, text) in regions {
                    let text = text.trim_end_matches('\n');
                    if text.is_empty() {
                        continue;
                    }
                    let fg = style.foreground;
                    let mut s = Style::new().fg(Color::Rgb(fg.r, fg.g, fg.b));
                    if style.font_style.contains(FontStyle::BOLD) {
                        s = s.add_modifier(Modifier::BOLD);
                    }
                    if style.font_style.contains(FontStyle::ITALIC) {
                        s = s.add_modifier(Modifier::ITALIC);
                    }
                    spans.push(Span::styled(text.to_string(), s));
                }
            }
            Err(_) => spans.push(Span::styled(
                line.trim_end_matches('\n').to_string(),
                Style::new().fg(crate::ui::WHITE),
            )),
        }
        out.push(Line::from(spans));
    }
    let mut guard = CACHE.lock().unwrap();
    let cache = guard.get_or_insert_with(Cache::default);
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(cache_key, (body_key, out.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distinct_colors(lines: &[Line]) -> usize {
        let mut set = std::collections::HashSet::new();
        for l in lines {
            for s in &l.spans {
                if let Some(c) = s.style.fg {
                    set.insert(format!("{c:?}"));
                }
            }
        }
        set.len()
    }

    #[test]
    fn python_and_shell_get_colored() {
        let py = highlight("tests/test_outputs.py", "import hashlib\n\ndef f(x):\n    return \"hi\"  # comment\n", "  ");
        assert!(distinct_colors(&py) > 2, "python should use several colors");
        let sh = highlight("solution/solve.sh", "#!/bin/bash\nif [ \"$PWD\" = \"/\" ]; then\n  echo \"no\"\nfi\n", "  ");
        assert!(distinct_colors(&sh) > 2, "shell should use several colors");
        let yml = highlight("environment/docker-compose.yaml", "services:\n  main:\n    image: ubuntu:24.04\n", "");
        assert!(distinct_colors(&yml) > 1, "yaml should use several colors");
    }

    #[test]
    fn unknown_files_fall_back_to_plain() {
        let lines = highlight("data.bin", "random stuff here\n", "  ");
        assert_eq!(distinct_colors(&lines), 1);
        assert!(lines[0].spans[0].content.starts_with("  "));
    }
}
