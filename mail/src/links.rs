//! Keep the destination in the text, including when quoting and forwarding.
//! Untrusted HTML never reaches GTK or a browser.
use gtk::glib::markup_escape_text;
use html5gum::{DefaultEmitter, Token, Tokenizer};
use linkify::{LinkFinder, LinkKind};
use url::Url;

pub const LABEL_LIMIT: usize = 128 * 1024;

fn destination(raw: &str) -> Option<Url> {
    if raw.len() > 8192 || raw.chars().any(crate::message::invisible) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    match url.scheme() {
        "https" | "http"
            if url.has_host() && url.username().is_empty() && url.password().is_none() =>
        {
            Some(url)
        }
        "mailto" if !url.has_host() => Some(url),
        _ => None,
    }
}

pub fn plain_html(html: &str) -> String {
    let mut emitter = DefaultEmitter::<usize>::new_with_span();
    emitter.naively_switch_states(true);
    let mut annotated = String::new();
    let mut copied = 0;
    let mut pending = None;
    for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
        match token {
            Token::StartTag(tag) if &*tag.name == b"a" => {
                pending = tag
                    .attributes
                    .get(b"href".as_slice())
                    .and_then(|v| std::str::from_utf8(v).ok())
                    .and_then(|s| destination(s.trim()))
                    .map(|url| (tag.span.end, url));
            }
            Token::EndTag(tag) if &*tag.name == b"a" => {
                let Some((start, url)) = pending.take() else {
                    continue;
                };
                let Some(slice) = html.get(copied..tag.span.end) else {
                    continue;
                };
                annotated.push_str(slice);
                copied = tag.span.end;
                let caption = html.get(start..tag.span.start).unwrap_or_default().trim();
                if destination(caption).as_ref() != Some(&url) {
                    annotated.push_str(" &lt;");
                    annotated.push_str(&markup_escape_text(url.as_str()));
                    annotated.push_str("&gt;");
                }
            }
            _ => {}
        }
    }
    annotated.push_str(&html[copied..]);
    mail_parser::html_to_text(&annotated)
}

// Use GTK's native, keyboard-accessible links. Only markup generated here
// is trusted. Keep large bodies on the plain TextView path.
pub fn markup(text: &str) -> Option<String> {
    if text.len() > LABEL_LIMIT {
        return None;
    }
    let mut out = String::new();
    let mut copied = 0;
    for link in LinkFinder::new().links(text).take(500) {
        if link.start() < copied {
            continue;
        }
        let (start, end, raw) = if *link.kind() == LinkKind::Email {
            if text[..link.start()].ends_with("mailto:") {
                let start = link.start() - "mailto:".len();
                let end = text[start..]
                    .find(['>', ' ', '\n', '\t'])
                    .map_or(text.len(), |i| start + i);
                (start, end, text[start..end].to_owned())
            } else {
                (
                    link.start(),
                    link.end(),
                    format!("mailto:{}", link.as_str()),
                )
            }
        } else {
            (link.start(), link.end(), link.as_str().to_owned())
        };
        let Some(url) = destination(&raw) else {
            continue;
        };
        if start < copied {
            continue;
        }
        out.push_str(&markup_escape_text(&text[copied..start]));
        out.push_str("<a href=\"");
        out.push_str(&markup_escape_text(url.as_str()));
        out.push_str("\">");
        out.push_str(&markup_escape_text(&text[start..end]));
        out.push_str("</a>");
        copied = end;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&markup_escape_text(&text[copied..]));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_keeps_destinations_without_images_or_active_content() {
        let plain = plain_html(
            r#"<p>Café <a HREF="https://example.test/ok?a=1&amp;b=2">Confirm</a>
            <a href='mailto:sam@example.test?subject=Hi'>Write</a></p><img src="https://tracker.test">
            <a href="javascript:noop()">Ignore</a><a href='file:///tmp/no'>Local</a>"#,
        );
        assert!(
            plain.contains("Confirm <https://example.test/ok?a=1&b=2>"),
            "{plain}"
        );
        assert!(
            !plain.contains("tracker") && !plain.contains("javascript") && !plain.contains("file:")
        );
        let markup = markup(&plain).unwrap();
        assert!(markup.contains("href=\"https://example.test/ok?a=1&amp;b=2\""));
        assert!(
            markup.contains("href=\"mailto:sam@example.test?subject=Hi\""),
            "{markup}"
        );
    }

    #[test]
    fn only_generated_links_are_active() {
        let rich = markup("<b>hi</b> & (https://example.test/page).").unwrap();
        assert!(rich.contains("&lt;b&gt;hi&lt;/b&gt; &amp;"));
        assert!(rich.contains("href=\"https://example.test/page\""));
        assert!(markup("ftp://example.test/ file:///tmp/local").is_none());
        assert!(destination("https://a@example.test").is_none());
    }
}
