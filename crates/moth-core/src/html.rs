//! HTML mail to the light Markdown the reader shows: headings, paragraphs,
//! bold, italics, lists, quotes and `[label](url)` links. Everything that is
//! only presentation goes: styles, scripts, layout tables (they become plain
//! line breaks), images and tracking pixels, and the hidden preview text
//! newsletters put at the top.

use html5gum::{Token, Tokenizer};

pub fn to_markdown(html: &str) -> String {
    let mut out = Writer::default();
    // Open elements, to match end tags and know what is hidden.
    let mut open: Vec<Open> = Vec::new();
    // How many of the open elements are list items: asked at every tag, so
    // counted rather than searched for.
    let mut in_li = 0usize;
    let mut list: Vec<Option<u32>> = Vec::new();

    for token in Tokenizer::new(html).flatten() {
        match token {
            Token::StartTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name).to_ascii_lowercase();
                let attr = |key: &str| {
                    tag.attributes
                        .get(key.as_bytes())
                        .map(|v| String::from_utf8_lossy(&v.value).into_owned())
                };
                let style = attr("style").map(|s| Style::parse(&s)).unwrap_or_default();
                let hidden = open.last().is_some_and(|o| o.hidden)
                    || matches!(
                        name.as_str(),
                        "script" | "style" | "head" | "title" | "template"
                    )
                    || style.hides
                    || attr("hidden").is_some()
                    || attr("aria-hidden").is_some_and(|v| v == "true") && name != "a";
                // A zero font size is inherited until an element sets its
                // own: hybrid layouts zero it on a wrapper and reset it in
                // each column.
                let tiny = style
                    .font_size_zero
                    .unwrap_or_else(|| open.last().is_some_and(|o| o.tiny));
                let void = tag.self_closing
                    || matches!(
                        name.as_str(),
                        "br" | "img" | "hr" | "meta" | "link" | "input" | "col" | "area" | "wbr"
                    );
                if !hidden {
                    match name.as_str() {
                        "br" => out.line_break(),
                        "hr" => out.block("---"),
                        "p" | "div" | "table" | "section" if in_li > 0 => {}
                        "p" | "div" | "table" | "section" | "article" | "header" | "footer"
                        | "center" | "main" | "address" | "figure" => out.paragraph(),
                        "tr" | "dt" | "dd" => out.line(),
                        "td" | "th" => out.cell(),
                        // In a list (a table of contents) a heading is bold
                        // item text; elsewhere a heading of its own.
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if in_li > 0 => out.mark("**"),
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            out.paragraph();
                            out.text_raw("# ");
                        }
                        "ul" => {
                            out.paragraph();
                            list.push(None);
                        }
                        "ol" => {
                            out.paragraph();
                            list.push(Some(0));
                        }
                        "li" => {
                            out.line();
                            let marker = match list.last_mut() {
                                Some(Some(n)) => {
                                    *n += 1;
                                    format!("{n}. ")
                                }
                                _ => "- ".to_owned(),
                            };
                            out.text_raw(&marker);
                        }
                        "blockquote" => {
                            out.paragraph();
                            out.push();
                        }
                        "a" => out.push(),
                        "b" | "strong" => out.mark("**"),
                        "i" | "em" => out.mark("*"),
                        _ => {}
                    }
                }
                // Nesting deeper than any real mail is not followed: the
                // text still shows, and closing tags stay quick.
                if !void && open.len() < MAX_DEPTH {
                    in_li += usize::from(name == "li");
                    open.push(Open {
                        href: (name == "a").then(|| attr("href")).flatten(),
                        in_list: in_li > usize::from(name == "li"),
                        name,
                        hidden,
                        quiet: style.quiet,
                        tiny,
                    });
                }
            }
            Token::EndTag(tag) => {
                let name = String::from_utf8_lossy(&tag.name).to_ascii_lowercase();
                // Close up to the matching element; stray end tags are ignored.
                let Some(at) = open.iter().rposition(|o| o.name == name) else {
                    continue;
                };
                for element in open.drain(at..).rev().collect::<Vec<_>>() {
                    in_li -= usize::from(element.name == "li");
                    if !element.hidden {
                        out.close(&element, &mut list);
                    }
                }
            }
            Token::String(text) if !open.last().is_some_and(|o| o.hidden || o.quiet || o.tiny) => {
                out.text(&String::from_utf8_lossy(&text.value));
            }
            _ => {}
        }
    }
    out.finish()
}

/// Elements open at once, at most, that are followed.
const MAX_DEPTH: usize = 256;

struct Open {
    name: String,
    /// Not shown, and neither is anything inside.
    hidden: bool,
    /// Its own text is not shown (max-height or opacity 0), but elements
    /// inside may be.
    quiet: bool,
    /// Font size 0 here, set on this element or inherited.
    tiny: bool,
    href: Option<String>,
    /// Inside a list item: headings there are bold text.
    in_list: bool,
}

/// What an inline style does to visibility.
#[derive(Debug, Default, PartialEq, Eq)]
struct Style {
    /// The element and everything in it is hidden.
    hides: bool,
    /// Only the element's own text is hidden: max-height or opacity 0.
    quiet: bool,
    /// `Some(true)` for font-size 0, `Some(false)` for any other font size.
    font_size_zero: Option<bool>,
}

impl Style {
    fn parse(style: &str) -> Self {
        let style: String = style
            .to_ascii_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let mut parsed = Self::default();
        for decl in style.split(';') {
            let decl = decl.trim_end_matches("!important");
            let Some((property, value)) = decl.split_once(':') else {
                continue;
            };
            match (property, value) {
                ("display", "none") | ("visibility", "hidden") | ("mso-hide", "all") => {
                    parsed.hides = true
                }
                ("max-height", v) | ("opacity", v) if is_zero(v) => parsed.quiet = true,
                ("font-size", v) => parsed.font_size_zero = Some(is_zero(v)),
                _ => {}
            }
        }
        parsed
    }
}

/// `0`, `0px`, `0.0em`, `0%` and the like.
fn is_zero(value: &str) -> bool {
    let number = value.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
    number.parse::<f32>().is_ok_and(|n| n == 0.0)
}

/// Whether a link may be opened: the web and mail only, nothing else an
/// app could be asked to open.
pub fn openable(target: &str) -> bool {
    let lower = target.get(..8).unwrap_or(target).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// The label to show for a link to `target`: a label that names another
/// site than the one the link goes to is replaced by where it really goes.
pub fn honest_label(label: &str, target: &str) -> String {
    match (label_host(label), href_host(target)) {
        (Some(shown), Some(real)) if !same_site(&shown, &real) => real,
        _ => label.to_owned(),
    }
}

/// The host of a link label that looks like a web address ("paypal.com",
/// "https://www.paypal.com/login"), lowercased.
fn label_host(label: &str) -> Option<String> {
    let label = label.trim().to_ascii_lowercase();
    if label.contains(char::is_whitespace) || label.contains('@') {
        return None;
    }
    let rest = label
        .strip_prefix("https://")
        .or_else(|| label.strip_prefix("http://"))
        .unwrap_or(&label);
    let host = rest
        .split(['/', '?', '#', ':'])
        .next()?
        .trim_end_matches('.');
    let parts: Vec<&str> = host.split('.').collect();
    let tld = parts.last()?;
    let valid = parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && tld.chars().count() >= 2
        && tld.chars().all(char::is_alphabetic)
        // A file name such as "report.pdf" is not a site. (Extensions that
        // are also real top-level domains, like .zip, still count.)
        && !matches!(
            *tld,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "jpg" | "jpeg"
                | "png" | "gif" | "txt" | "csv" | "htm" | "html" | "ics" | "vcf"
        );
    valid.then(|| host.to_owned())
}

/// The host of an http(s) link, lowercased.
fn href_host(href: &str) -> Option<String> {
    let (scheme, rest) = href.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Whether a label naming `shown` honestly describes a link to `real`: the
/// same host, `www.` aside, or a subdomain of it (tracking hosts such as
/// `click.example.com` for a label `example.com`).
fn same_site(shown: &str, real: &str) -> bool {
    let shown = shown.strip_prefix("www.").unwrap_or(shown);
    let real = real.strip_prefix("www.").unwrap_or(real);
    real == shown || real.ends_with(&format!(".{shown}"))
}

/// Builds the Markdown. Text goes into the innermost buffer; links and
/// quotes get a buffer of their own so they can be wrapped when they close.
#[derive(Default)]
struct Writer {
    done: String,
    stack: Vec<String>,
    /// Emphasis markers waiting for text, so empty `<b></b>` leaves nothing.
    pending: Vec<&'static str>,
    /// Markers written, to close them in order.
    written: Vec<&'static str>,
}

impl Writer {
    fn buf(&mut self) -> &mut String {
        self.stack.last_mut().unwrap_or(&mut self.done)
    }

    fn text(&mut self, text: &str) {
        let mut collapsed = String::with_capacity(text.len());
        let mut space = false;
        for c in text.chars() {
            if c.is_whitespace() && c != '\u{a0}' {
                space = true;
            } else {
                if space {
                    collapsed.push(' ');
                }
                space = false;
                collapsed.push(c);
            }
        }
        if space {
            collapsed.push(' ');
        }
        if collapsed.trim().is_empty() {
            // Whitespace between words, not at a line start.
            let buf = self.buf();
            if !collapsed.is_empty() && !buf.is_empty() && !buf.ends_with([' ', '\n']) {
                buf.push(' ');
            }
            return;
        }
        let at_line_start = self.buf().is_empty() || self.buf().ends_with('\n');
        let text = if at_line_start {
            collapsed.trim_start()
        } else {
            collapsed.as_str()
        };
        // Leading space goes before any opening marker: "a **b**", not "a** b**".
        let (lead, rest) = match text.strip_prefix(' ') {
            Some(rest) => (" ", rest),
            None => ("", text),
        };
        let pending = std::mem::take(&mut self.pending);
        let buf = self.buf();
        if !lead.is_empty() && !buf.ends_with(' ') {
            buf.push(' ');
        }
        for marker in &pending {
            buf.push_str(marker);
        }
        buf.push_str(rest);
        self.written.extend(pending);
    }

    fn text_raw(&mut self, text: &str) {
        self.buf().push_str(text);
    }

    fn mark(&mut self, marker: &'static str) {
        self.pending.push(marker);
    }

    fn close_mark(&mut self, marker: &'static str) {
        if let Some(i) = self.pending.iter().rposition(|m| *m == marker) {
            self.pending.remove(i);
            return;
        }
        if let Some(i) = self.written.iter().rposition(|m| *m == marker) {
            self.written.remove(i);
            // Trailing space (also no-break space) goes after the closing
            // marker: "**bold** next", not "**bold **next".
            let buf = self.buf();
            let kept = buf.trim_end_matches([' ', '\u{a0}']).len();
            let trailing = buf.len() > kept;
            buf.truncate(kept);
            if buf.ends_with(marker) && buf.len() >= marker.len() {
                // Nothing but space was emphasised.
                buf.truncate(buf.len() - marker.len());
            } else {
                buf.push_str(marker);
            }
            if trailing {
                buf.push(' ');
            }
        }
    }

    fn push(&mut self) {
        self.stack.push(String::new());
    }

    fn pop(&mut self) -> String {
        self.stack.pop().unwrap_or_default()
    }

    fn line_break(&mut self) {
        let buf = self.buf();
        while buf.ends_with(' ') {
            buf.pop();
        }
        buf.push('\n');
    }

    /// Start a new line unless at one.
    fn line(&mut self) {
        let buf = self.buf();
        while buf.ends_with(' ') {
            buf.pop();
        }
        if !buf.is_empty() && !buf.ends_with('\n') {
            buf.push('\n');
        }
    }

    /// Start a new paragraph unless at one.
    fn paragraph(&mut self) {
        self.line();
        let buf = self.buf();
        if !buf.is_empty() && !buf.ends_with("\n\n") {
            buf.push('\n');
        }
    }

    /// Table cells: layout tables put whole sections in cells, data tables
    /// short values. A line break serves both well enough.
    fn cell(&mut self) {
        self.line();
    }

    fn block(&mut self, text: &str) {
        self.paragraph();
        self.text_raw(text);
        self.paragraph();
    }

    fn close(&mut self, element: &Open, list: &mut Vec<Option<u32>>) {
        match element.name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if element.in_list => self.close_mark("**"),
            // Block elements inside a list item must not break it up.
            "p" | "div" | "table" | "section" if element.in_list => {}
            "p" | "div" | "table" | "section" | "article" | "header" | "footer" | "center"
            | "main" | "address" | "figure" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.paragraph()
            }
            "tr" | "li" | "dt" | "dd" => self.line(),
            "ul" | "ol" => {
                list.pop();
                self.paragraph();
            }
            "b" | "strong" => self.close_mark("**"),
            "i" | "em" => self.close_mark("*"),
            "blockquote" => {
                let inner = self.pop();
                let quoted: Vec<String> = inner
                    .trim()
                    .lines()
                    .map(|l| {
                        if l.is_empty() {
                            ">".into()
                        } else {
                            format!("> {l}")
                        }
                    })
                    .collect();
                if !quoted.is_empty() {
                    self.paragraph();
                    self.text_raw(&quoted.join("\n"));
                    self.paragraph();
                }
            }
            "a" => {
                let label = self.pop();
                let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                let label = label.replace("**", "").replace('*', "");
                let Some(href) = element.href.as_deref().map(str::trim) else {
                    self.text(&label);
                    return;
                };
                // A link without text is a picture: leave it out.
                if label.is_empty() {
                    return;
                }
                let plain = href
                    .strip_prefix("mailto:")
                    .is_some_and(|address| address.eq_ignore_ascii_case(&label))
                    || href.trim_end_matches('/') == label.trim_end_matches('/');
                if plain || !openable(href) {
                    self.text(&label);
                } else {
                    let label = honest_label(&label, href);
                    let buf = self.buf();
                    if !buf.is_empty() && !buf.ends_with([' ', '\n', '(']) {
                        buf.push(' ');
                    }
                    buf.push_str(&format!("[{}]({href})", label.replace(']', ")")));
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> String {
        while let Some(inner) = self.stack.pop() {
            self.done.push_str(&inner);
        }
        let mut out = String::new();
        let mut blank = 0;
        for line in self.done.lines() {
            let line = line.trim_end();
            if line.trim().is_empty() {
                blank += 1;
                continue;
            }
            if !out.is_empty() {
                out.push_str(if blank > 0 { "\n\n" } else { "\n" });
            }
            blank = 0;
            out.push_str(line.trim_start());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::to_markdown;

    #[test]
    fn structure_and_inline_formatting() {
        let html = r#"<html><head><style>p { color: red }</style><title>x</title></head><body>
            <div style="display:none;max-height:0">Preview text you never see</div>
            <h2>Brainstorming Day</h2>
            <p>Hallo <b>Zoe</b>, see <a href="https://x.ch/r/1?a=b">the  map</a>.</p>
            <p>Line one<br>Line two</p>
            <ul><li>first</li><li><em>second</em></li></ul>
            <ol><li>one</li><li>two</li></ol>
            <a href="https://x.ch/banner"><img src="b.png"></a>
            <blockquote>quoted<br>text</blockquote>
            <p>Mail <a href="mailto:zoe@example.ch">zoe@example.ch</a></p>
            <img src="https://track.er/pixel.gif" width="1" height="1">
        </body></html>"#;
        assert_eq!(
            to_markdown(html),
            "# Brainstorming Day\n\n\
             Hallo **Zoe**, see [the map](https://x.ch/r/1?a=b).\n\n\
             Line one\nLine two\n\n\
             - first\n- *second*\n\n\
             1. one\n2. two\n\n\
             > quoted\n> text\n\n\
             Mail zoe@example.ch"
        );
    }

    #[test]
    fn layout_tables_become_lines_and_entities_decode() {
        let html = "<table><tr><td>Wann:&nbsp;24.10.</td><td>13:00&nbsp;Uhr</td></tr>\
                    <tr><td>Wo: Biel &amp; Umgebung</td></tr></table>";
        assert_eq!(
            to_markdown(html),
            "Wann:\u{a0}24.10.\n13:00\u{a0}Uhr\nWo: Biel & Umgebung"
        );
    }

    #[test]
    fn headings_in_lists_stay_in_the_item() {
        let html = "<p>In diesem Newsletter:</p><ul><li><h3>Wahlplattformen</h3></li>\
                    <li><p><h3>Bildungstag</h3></p></li></ul>";
        assert_eq!(
            to_markdown(html),
            "In diesem Newsletter:\n\n- **Wahlplattformen**\n- **Bildungstag**"
        );
    }

    #[test]
    fn hybrid_columns_survive_a_zero_font_size_wrapper() {
        let html = r#"<div style="font-size:0; max-height:0px">&nbsp;
            <div style="display:inline-block; font-size:14px">Left column</div>
            <div style="display:inline-block;font-size: 16px !important">Right column</div>
            </div>"#;
        assert_eq!(to_markdown(html), "Left column\n\nRight column");
    }

    #[test]
    fn zero_font_size_is_inherited_until_reset() {
        let html = r#"<p style="font-size:0">gap <b>still tiny</b>
            <span style="font-size:12px">shown</span></p>"#;
        assert_eq!(to_markdown(html), "shown");
    }

    #[test]
    fn max_height_and_opacity_hide_only_own_text() {
        let html = r#"<div style="max-height:0;overflow:hidden">Preview</div>
            <div style="opacity:0">x<p>Inner</p></div>"#;
        assert_eq!(to_markdown(html), "Inner");
    }

    #[test]
    fn display_none_and_hidden_hide_everything_inside() {
        let html = r#"<div style="display: none"><p style="font-size:14px">a</p></div>
            <div hidden><p>b</p></div><div aria-hidden="true"><p>c</p></div>
            <div style="visibility:hidden"><p>d</p></div><p>e</p>"#;
        assert_eq!(to_markdown(html), "e");
    }

    #[test]
    fn disguised_link_labels_show_the_real_host() {
        let md = |html: &str| to_markdown(html);
        assert_eq!(
            md(r#"<a href="https://evil.example/x">paypal.com/login</a>"#),
            "[evil.example](https://evil.example/x)"
        );
        assert_eq!(
            md(r#"<a href="http://user@Evil.Example:8080/">https://www.PayPal.com</a>"#),
            "[evil.example](http://user@Evil.Example:8080/)"
        );
        // Honest labels stay.
        assert_eq!(
            md(r#"<a href="https://www.paypal.com/login">paypal.com</a>"#),
            "[paypal.com](https://www.paypal.com/login)"
        );
        assert_eq!(
            md(r#"<a href="https://click.example.com/t/1">example.com/offer</a>"#),
            "[example.com/offer](https://click.example.com/t/1)"
        );
        assert_eq!(
            md(r#"<a href="https://drive.example/f">report.pdf</a>"#),
            "[report.pdf](https://drive.example/f)"
        );
        assert_eq!(
            md(r#"<a href="https://x.ch/r">Read more</a>"#),
            "[Read more](https://x.ch/r)"
        );
    }

    #[test]
    fn empty_emphasis_leaves_nothing() {
        assert_eq!(to_markdown("<p>a<b> </b>b <strong></strong>c</p>"), "a b c");
        assert_eq!(to_markdown("<p>a <b>bold </b>end</p>"), "a **bold** end");
        assert_eq!(to_markdown("<li><b>Wahl&nbsp;</b></li>"), "- **Wahl**");
    }

    /// Mail made of endless unclosed tags reads quickly.
    #[test]
    fn deep_nesting_stays_fast() {
        let started = std::time::Instant::now();
        let html = format!("<p>{}hi{}</p>", "<i>".repeat(100_000), "</b>".repeat(1_000));
        let text = to_markdown(&html);
        assert!(text.contains("hi"));
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }
}
