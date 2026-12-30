use adw::prelude::*;
use gtk::glib;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Language {
    #[default]
    Plain,
    Markdown,
    Code(&'static str),
}

impl Language {
    pub fn from_name(name: &str) -> Self {
        match name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "md" | "markdown" | "mdown" => Self::Markdown,
            "rs" => Self::Code("Rust"),
            "py" => Self::Code("Python"),
            "c" | "h" | "cpp" | "hpp" | "cc" => Self::Code("C / C++"),
            "js" | "mjs" | "jsx" => Self::Code("JavaScript"),
            "ts" | "tsx" => Self::Code("TypeScript"),
            "sh" | "bash" => Self::Code("Shell"),
            "go" => Self::Code("Go"),
            "java" => Self::Code("Java"),
            "html" | "htm" => Self::Code("HTML"),
            "xml" => Self::Code("XML"),
            "css" => Self::Code("CSS"),
            "json" => Self::Code("JSON"),
            "toml" => Self::Code("TOML"),
            "yaml" | "yml" => Self::Code("YAML"),
            _ => Self::Plain,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "Plain Text",
            Self::Markdown => "Markdown",
            Self::Code(label) => label,
        }
    }

    fn pattern(self) -> Option<glib::Regex> {
        // Each alternative has one capture, in the order of the text tags.
        let pattern = match self {
            Self::Plain => return None,
            Self::Markdown => {
                r"(?m)^(#{1,6} .+| *[-*+] | *> )|(`[^`\n]+`)|([*][*][^*\n]+[*][*])|(\[[^\]\n]+\]\([^)\n]+\))"
            }
            Self::Code("JSON") => {
                r#"("(?:\\.|[^"\\\n])*")(?=\s*:)|("(?:\\.|[^"\\\n])*")|(\b(?:true|false|null)\b)|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)"#
            }
            Self::Code(_) => {
                r#"(?m)(//.*|^\s*#.*)|("(?:\\.|[^"\\\n])*"|'[^'\n]*')|(\b(?:fn|let|mut|pub|use|mod|impl|enum|trait|struct|match|self|async|await|return|if|else|elif|for|in|while|loop|break|continue|const|static|var|function|class|def|from|import|export|true|false|null|None|True|False|int|void|char|bool|type|new|case|switch|try|except|catch|as)\b)|(\b\d+(?:\.\d+)?\b)"#
            }
        };
        glib::Regex::new(
            pattern,
            glib::RegexCompileFlags::DEFAULT,
            glib::RegexMatchFlags::DEFAULT,
        )
        .expect("syntax pattern")
    }
}

pub struct Highlight {
    tags: [gtk::TextTag; 4],
    pattern: Option<glib::Regex>,
    tagged: std::cell::Cell<bool>,
}

impl Highlight {
    pub fn new(buffer: &gtk::TextBuffer) -> Self {
        let tags = std::array::from_fn(|_| {
            let tag = gtk::TextTag::new(None);
            buffer.tag_table().add(&tag);
            tag
        });
        Self {
            tags,
            pattern: None,
            tagged: std::cell::Cell::new(false),
        }
    }

    pub fn configure(&mut self, lang: Language) {
        self.pattern = lang.pattern();
        self.tags[0].set_weight(if lang == Language::Markdown { 700 } else { 400 });
        self.tags[2].set_weight(600);
        self.update_colors(&adw::StyleManager::default());
    }

    pub fn update_colors(&self, style: &adw::StyleManager) {
        let colors = if style.is_dark() {
            ["#99c1f1", "#8ff0a4", "#dc8add", "#ffbe6f"]
        } else {
            ["#1a5fb4", "#20713b", "#813d9c", "#a34705"]
        };
        for (tag, color) in self.tags.iter().zip(colors) {
            tag.set_foreground((!style.is_high_contrast()).then_some(color));
        }
    }

    fn supported(&self, buffer: &gtk::TextBuffer) -> bool {
        self.pattern.is_some() && buffer.char_count() <= 128 * 1024
    }

    pub fn needed(&self, buffer: &gtk::TextBuffer) -> bool {
        self.tagged.get() || self.supported(buffer)
    }

    pub fn apply(&self, buffer: &gtk::TextBuffer) {
        let (start, end) = buffer.bounds();
        if self.tagged.replace(false) {
            buffer.remove_all_tags(&start, &end);
        }
        let Some(pattern) = &self.pattern else { return };
        // Bound work on the UI thread, including for very dense generated code.
        if !self.supported(buffer) {
            return;
        }
        let text = buffer.text(&start, &end, true);
        let Ok(found) = pattern.match_(text.as_gstr(), glib::RegexMatchFlags::DEFAULT) else {
            return;
        };
        let (mut byte, mut offset) = (0, 0);
        for _ in 0..8000 {
            if !found.matches() {
                break;
            }
            let Some((a, b)) = found.fetch_pos(0) else {
                break;
            };
            let (a, b) = (a as usize, b as usize);
            let first = offset + text[byte..a].chars().count() as i32;
            offset = first + text[a..b].chars().count() as i32;
            byte = b;
            self.tagged.set(true);
            buffer.apply_tag(
                &self.tags[found.match_count() as usize - 2],
                &buffer.iter_at_offset(first),
                &buffer.iter_at_offset(offset),
            );
            if !found.next().unwrap_or(false) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_language_and_match_unicode() {
        for (file, sample) in [
            ("notes.MD", "# Café"),
            ("main.rs", "let x = 1;"),
            ("data.json", r#"{"é":-1.0e+4}"#),
        ] {
            let pattern = Language::from_name(file).pattern().unwrap();
            let text = glib::GString::from(sample);
            let found = pattern
                .match_(text.as_gstr(), glib::RegexMatchFlags::DEFAULT)
                .unwrap();
            assert!(found.matches());
            assert!((2..=5).contains(&found.match_count()));
        }
        assert!(Language::from_name("notes.txt").pattern().is_none());
    }
}
