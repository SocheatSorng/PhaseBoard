//! Markdown to safe HTML, for task descriptions written by Claude or by you.
//!
//! Two layers:
//! 1. raw HTML in the Markdown is not passed through: it is shown as text;
//! 2. the HTML that `pulldown-cmark` produces is cleaned by `ammonia` with an allow-list:
//!    no images, no scripts or event attributes, links only to `http`, `https` and `mailto`,
//!    and every link gets `rel="noopener noreferrer"`.

use std::collections::HashSet;
use std::sync::LazyLock;

use ammonia::{Builder, UrlRelative};
use pulldown_cmark::{Event, Options, Parser, html};

static CLEANER: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut b = Builder::default();
    b.rm_tags(["img"])
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .url_relative(UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer"));
    b
});

/// Renders Markdown as HTML that is safe to put in a page.
#[must_use]
pub fn render(markdown: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(markdown, options).map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        other => other,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    CLEANER.clean(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::render;

    #[test]
    fn keeps_the_usual_markdown() {
        let html = render("# Title\n\n- one\n- two\n\n`code` and **bold**\n\n```\nblock\n```\n");
        for want in [
            "<h1>Title</h1>",
            "<li>one</li>",
            "<code>code</code>",
            "<strong>bold</strong>",
            "<pre><code>block",
        ] {
            assert!(html.contains(want), "{want} missing from {html}");
        }
    }

    #[test]
    fn links_keep_http_and_get_rel() {
        let html = render("[site](https://example.com/a?b=1)");
        assert!(
            html.contains("href=\"https://example.com/a?b=1\""),
            "{html}"
        );
        assert!(html.contains("rel=\"noopener noreferrer\""), "{html}");
    }

    #[test]
    fn raw_html_is_shown_as_text() {
        let html = render("<b>hi</b> <script>alert(1)</script>\n\n<div onclick=x>block</div>");
        assert!(!html.contains("<b>"), "{html}");
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<div"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
    }

    #[test]
    fn dangerous_links_and_images_are_removed() {
        for md in [
            "[x](javascript:alert(1))",
            "[x](JaVaScRiPt:alert(1))",
            "[x](data:text/html;base64,PHNjcmlwdD4=)",
            "[x](vbscript:msgbox)",
            "<javascript:alert(1)>",
            "![img](https://example.com/x.png)",
            "![img](data:image/png;base64,AAAA)",
        ] {
            // The words may stay as text; they must never be a URL.
            let html = render(md).to_ascii_lowercase();
            for bad in [
                "href=\"javascript",
                "href=\"data",
                "href=\"vbscript",
                "src=",
            ] {
                assert!(!html.contains(bad), "{md}: {html}");
            }
            assert!(!html.contains("<img"), "{md}: {html}");
        }
    }
}
