//! Turns a plain-text body into something that reads like a letter:
//! paragraphs, headings, quotes, lists, a quiet signature, and inline bold,
//! italics and tidy links. Plain-text mail (and the text part of HTML
//! newsletters) is full of hard wraps, runs of blank lines, invisible
//! filler characters and raw tracking URLs; this cleans all of that up.

use crate::links;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    /// Quoted lines, one level of `>` removed.
    Quote(String),
    /// List items, without their markers; `true` for numbered lists.
    List(bool, Vec<String>),
    Rule,
    /// Everything after a `-- ` line.
    Signature(String),
}

/// A piece of text in a paragraph and how it looks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub link: Option<String>,
}

pub fn blocks(body: &str) -> Vec<Block> {
    let clean = clean(body);
    let mut out = Vec::new();
    let mut signature: Option<Vec<&str>> = None;

    for paragraph in clean.split("\n\n") {
        let lines: Vec<&str> = paragraph.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        if let Some(sig) = &mut signature {
            if !sig.is_empty() {
                sig.push("");
            }
            sig.extend(lines);
            continue;
        }
        // A "-- " line starts the signature, even mid-paragraph.
        if let Some(i) = lines.iter().position(|l| l.trim_end() == "--") {
            if i > 0 {
                out.extend(block(&lines[..i]));
            }
            signature = Some(lines[i + 1..].to_vec());
            continue;
        }
        out.extend(block(&lines));
    }
    if let Some(sig) = signature.filter(|s| !s.is_empty()) {
        out.push(Block::Signature(sig.join("\n")));
    }
    // Newsletters repeat lines ("View in browser" twice) once their
    // pictures are gone.
    out.dedup_by(|a, b| match (visible(a), visible(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    });
    // A list whose items are separated by blank lines is still one list.
    out.dedup_by(|next, list| match (list, next) {
        (Block::List(a, items), Block::List(b, more)) if a == b => {
            items.append(more);
            true
        }
        _ => false,
    });
    promote_headings(&mut out);
    out
}

/// "Herzlich", "Liebe Grüsse", "…wünscht Ihnen": the line before a name.
fn sign_off(text: &str) -> bool {
    const STARTS: [&str; 22] = [
        "herzlich",
        "liebe grüsse",
        "liebe grüße",
        "liebi grüess",
        "viele grüsse",
        "viele grüße",
        "beste grüsse",
        "beste grüße",
        "freundliche grüsse",
        "freundliche grüße",
        "mit freundlichen",
        "gruss",
        "gruß",
        "lg",
        "best",
        "kind regards",
        "regards",
        "cheers",
        "thanks",
        "danke",
        "merci",
        "bis bald",
    ];
    let last = text.lines().last().unwrap_or_default().trim();
    let lower = last.trim_end_matches([',', '.', '!']).trim().to_lowercase();
    let starts = STARTS.iter().any(|s| {
        lower.strip_prefix(s).is_some_and(|rest| {
            rest.chars().next().is_none_or(|c| !c.is_alphabetic()) || *s == "herzlich"
        })
    });
    starts
        || [
            "wünscht ihnen",
            "wünscht dir",
            "wünscht euch",
            "wünschen ihnen",
            "wishes you",
        ]
        .iter()
        .any(|e| lower.ends_with(e))
}

/// Newsletters repeat the subject as a heading near the top; the reader
/// already shows it as the title.
pub fn without_subject(mut blocks: Vec<Block>, subject: &str) -> Vec<Block> {
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let subject = norm(subject);
    if subject.is_empty() {
        return blocks;
    }
    let repeat = blocks.iter().take(4).position(|b| {
        matches!(b, Block::Heading(_) | Block::Paragraph(_))
            && visible(b).is_some_and(|text| norm(&text) == subject)
    });
    if let Some(i) = repeat {
        blocks.remove(i);
    }
    blocks
}

/// A block's text as shown, so repeats with different tracking links count
/// as the same.
fn visible(block: &Block) -> Option<String> {
    match block {
        Block::Paragraph(t) | Block::Heading(t) => {
            Some(runs(t).into_iter().map(|r| r.text).collect())
        }
        _ => None,
    }
}

/// A short line on its own before a long paragraph is a section title in
/// all but name (the text version of an HTML heading). Greetings are not.
fn promote_headings(blocks: &mut [Block]) {
    const GREETINGS: [&str; 16] = [
        "hallo", "hoi", "hi", "hey", "hello", "dear", "lieber", "liebe", "liebi", "guten",
        "grüezi", "sehr", "salut", "ciao", "bonjour", "good",
    ];
    for i in 1..blocks.len().saturating_sub(1) {
        let Block::Paragraph(text) = &blocks[i] else {
            continue;
        };
        // Long as read: a button's tracking link does not count.
        let next_is_long = matches!(&blocks[i + 1], Block::Paragraph(_))
            && visible(&blocks[i + 1]).is_some_and(|t| t.chars().count() >= 80);
        // "Ihr Buchladen Brunner Team" after "…wünscht Ihnen" signs the letter.
        let after_sign_off = matches!(&blocks[i - 1], Block::Paragraph(t) if sign_off(t));
        let words = text.split_whitespace().count();
        let first = text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let heading = next_is_long
            && !after_sign_off
            && !sign_off(text)
            && (1..=8).contains(&words)
            && text.chars().filter(|c| c.is_alphabetic()).count() >= 4
            && text.chars().count() <= 50
            && !text.contains('\n')
            && !text.ends_with(['.', ',', ';', '!', '?'])
            // "Wann: 24.10., 13 Uhr" is a detail, not a title.
            && !text.contains(':')
            && !text.contains("http")
            // Bylines and nav rows: "Von Redaktion • 24. Dez.", "A | B".
            && !text.contains(['\u{2022}', '|', '\u{00b7}'])
            && !text.contains('@')
            && !GREETINGS.contains(&first.trim_matches(|c: char| !c.is_alphabetic()));
        if heading {
            blocks[i] = Block::Heading(text.clone());
        }
    }
    // Bold or marked up as a heading, the name under a sign-off still
    // belongs to it.
    for i in 1..blocks.len() {
        if let (Block::Paragraph(before), Block::Heading(name)) = (&blocks[i - 1], &blocks[i])
            && sign_off(before)
        {
            blocks[i] = Block::Paragraph(name.clone());
        }
    }
}

/// How a paragraph that is nothing but a link should look.
pub enum Lone {
    /// A bare URL, usually a picture in the original: small and quiet.
    Url(String, String),
    /// "Label ↗": a button in the original. The label becomes the link.
    Action(String, String),
}

pub fn lone_link(text: &str) -> Option<Lone> {
    let runs = runs(text);
    match runs.as_slice() {
        [only] => {
            let target = only.link.clone().filter(|t| !t.starts_with("mailto:"))?;
            let label = only.text.trim();
            // A URL shown as itself, or a real label (a button in HTML).
            let url_like = !label.contains(' ') && (label.contains('/') || label.contains('.'));
            if url_like {
                Some(Lone::Url(label.to_owned(), target))
            } else if label.chars().count() <= 48 {
                Some(Lone::Action(label.to_owned(), target))
            } else {
                None
            }
        }
        [label, arrow]
            if label.link.is_none()
                && arrow.text == "\u{2197}"
                && label.text.trim().chars().count() <= 48 =>
        {
            Some(Lone::Action(
                label.text.trim().to_owned(),
                arrow.link.clone().unwrap_or_default(),
            ))
        }
        _ => None,
    }
}

/// A block ready to draw, its inline formatting parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Paragraph(Vec<Run>),
    Heading(Vec<Run>),
    Quote(Vec<Run>),
    List(bool, Vec<Vec<Run>>),
    Rule,
    Signature(Vec<Run>),
    /// A bare URL on its own: label and target.
    Url(String, String),
    /// A lone labelled link, a button in the original.
    Action(String, String),
    /// Newsletter furniture ("View in browser", a row of links): one small,
    /// quiet line.
    Quiet(Vec<Run>),
}

/// The body as it is drawn: blocks with their formatting parsed, the
/// repeated subject and boilerplate links taken out.
pub fn letter(body: &str, subject: &str) -> Vec<Shown> {
    let mut out = Vec::new();
    for block in without_subject(blocks(body), subject) {
        let shown = match block {
            Block::Paragraph(text) => {
                let runs = runs(&text);
                if let Some(links) = link_row(&runs) {
                    Shown::Quiet(links)
                } else {
                    match lone_link(&text) {
                        Some(Lone::Url(label, target)) => Shown::Url(label, target),
                        Some(Lone::Action(label, target)) if web_version(&label) => {
                            // First thing in the mail: just drop it.
                            if out.is_empty() {
                                continue;
                            }
                            Shown::Quiet(vec![Run {
                                text: label,
                                link: Some(target),
                                ..Run::default()
                            }])
                        }
                        Some(Lone::Action(label, target)) => Shown::Action(label, target),
                        None => Shown::Paragraph(runs),
                    }
                }
            }
            Block::Heading(text) => Shown::Heading(runs(&text)),
            Block::Quote(text) => Shown::Quote(runs(&text)),
            Block::List(numbered, items) => {
                Shown::List(numbered, items.iter().map(|i| runs(i.trim())).collect())
            }
            Block::Rule => Shown::Rule,
            Block::Signature(text) => Shown::Signature(runs(&text)),
        };
        out.push(shown);
    }
    out
}

/// "View this email in your browser" and its translations.
fn web_version(label: &str) -> bool {
    const PHRASES: [&str; 12] = [
        "in your browser",
        "view in browser",
        "view online",
        "view this email",
        "web version",
        "im browser",
        "webversion",
        "web-version",
        "online ansehen",
        "online anzeigen",
        "online lesen",
        "dans votre navigateur",
    ];
    let lower = label.to_lowercase();
    PHRASES.iter().any(|p| lower.contains(p))
}

/// A paragraph that is only links separated by `|`, `·` or `•`: a nav row.
/// Returns the links joined by quiet dots.
fn link_row(runs: &[Run]) -> Option<Vec<Run>> {
    let links = runs.iter().filter(|r| r.link.is_some()).count();
    let separated = runs
        .iter()
        .filter(|r| r.link.is_none())
        .any(|r| r.text.contains(['|', '\u{b7}', '\u{2022}']));
    let only_links = runs.iter().all(|r| {
        r.link.is_some()
            || r.text
                .chars()
                .all(|c| c.is_whitespace() || matches!(c, '|' | '\u{b7}' | '\u{2022}'))
    });
    if links < 2 || !separated || !only_links {
        return None;
    }
    let mut out = Vec::new();
    for run in runs.iter().filter(|r| r.link.is_some()) {
        if !out.is_empty() {
            out.push(Run {
                text: "  \u{b7}  ".into(),
                ..Run::default()
            });
        }
        out.push(Run {
            text: run.text.trim().to_owned(),
            link: run.link.clone(),
            ..Run::default()
        });
    }
    Some(out)
}

fn block(lines: &[&str]) -> Vec<Block> {
    // Long lines mean the sender did not hard-wrap: each long line is a
    // paragraph of its own (HTML mail turned into text often separates its
    // paragraphs with a single line break). Runs of short lines, like an
    // address, stay together.
    let unwrapped = lines.iter().any(|l| l.trim().chars().count() > 90);
    if unwrapped && lines.len() > 1 {
        let mut out = Vec::new();
        let mut short: Vec<&str> = Vec::new();
        for line in lines {
            if line.trim().chars().count() >= 48 {
                if !short.is_empty() {
                    out.extend(single(&std::mem::take(&mut short)));
                }
                out.extend(single(&[line]));
            } else {
                short.push(line);
            }
        }
        if !short.is_empty() {
            out.extend(single(&short));
        }
        return out;
    }
    single(lines).into_iter().collect()
}

fn single(lines: &[&str]) -> Option<Block> {
    let first = lines[0].trim();
    // "Title" underlined with dashes or equals signs, as plain-text mail
    // (Mailchimp's "** Title" among it) writes headings.
    let underline = |l: &str| {
        let l = l.trim();
        l.len() >= 3 && (l.chars().all(|c| c == '-') || l.chars().all(|c| c == '='))
    };
    if lines.len() == 2 && underline(lines[1]) && !underline(first) {
        let title = first.trim_start_matches('*').trim();
        return Some(Block::Heading(title.to_owned()));
    }
    if lines.len() == 1
        && let Some(title) = first.strip_prefix("** ")
        && !title.contains("**")
    {
        return Some(Block::Heading(title.trim().to_owned()));
    }
    if lines.iter().all(|l| l.trim_start().starts_with('>')) {
        let text: Vec<&str> = lines
            .iter()
            .map(|l| {
                let l = l.trim_start().strip_prefix('>').unwrap_or(l);
                l.strip_prefix(' ').unwrap_or(l)
            })
            .collect();
        return Some(Block::Quote(reflow(&text)));
    }
    if lines.len() == 1 {
        if first.len() >= 3 && first.chars().all(|c| "-_=*~·•".contains(c)) {
            return Some(Block::Rule);
        }
        if let Some(heading) = first.strip_prefix('#') {
            return Some(Block::Heading(
                heading.trim_start_matches('#').trim().to_owned(),
            ));
        }
        if let Some(inner) = first.strip_prefix("**").and_then(|r| r.strip_suffix("**"))
            && !inner.contains("**")
        {
            return Some(Block::Heading(inner.trim().to_owned()));
        }
        let letters: Vec<char> = first.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() >= 4
            && first.chars().count() <= 60
            && letters.iter().all(|c| !c.is_lowercase())
        {
            return Some(Block::Heading(first.to_owned()));
        }
    }
    let items: Option<Vec<(bool, &str)>> = lines.iter().map(|l| list_item(l)).collect();
    if let Some(items) = items {
        let numbered = items.iter().all(|(n, _)| *n);
        return Some(Block::List(
            numbered,
            items.into_iter().map(|(_, t)| t.to_owned()).collect(),
        ));
    }
    let trimmed: Vec<&str> = lines.iter().map(|l| l.trim()).collect();
    Some(Block::Paragraph(reflow(&trimmed)))
}

/// `- item`, `* item`, `• item` or `1. item` / `1) item`.
fn list_item(line: &str) -> Option<(bool, &str)> {
    let line = line.trim_start();
    for marker in ["- ", "* ", "• ", "· ", "– "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return Some((false, rest.trim()));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let rest = &line[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, rest.trim()));
        }
    }
    None
}

/// Joins hard-wrapped lines back into flowing text, but keeps short lines
/// (addresses, "Liebe Grüsse / Jonas") on their own. A line counts as
/// wrapped when it is about as long as the longest line around it.
fn reflow(lines: &[&str]) -> String {
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let wrap_at = 48.max(longest * 7 / 10);
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        out.push_str(line);
        if i + 1 < lines.len() {
            out.push(if line.chars().count() >= wrap_at {
                ' '
            } else {
                '\n'
            });
        }
    }
    out
}

/// Normalises line endings and spaces, drops invisible filler characters
/// (newsletters pad their preview text with them) and collapses runs of
/// blank lines.
fn clean(body: &str) -> String {
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(body.len());
    let mut blank = 0;
    for line in body.lines() {
        let line: String = line
            .chars()
            .filter(|c| {
                !matches!(
                    c,
                    '\u{200b}'..='\u{200f}' | '\u{034f}' | '\u{feff}' | '\u{ad}' | '\u{2060}'
                )
            })
            .map(|c| if c == '\u{a0}' || c == '\t' { ' ' } else { c })
            .collect();
        // "Hallo ," from a newsletter's empty name field.
        let line = line.trim_end().replace(" ,", ",");
        let line = line.as_str();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

/// Inline formatting: `**bold**`, `*italic*`/`_italic_`, and links. A link
/// in brackets after its label (`Read more [https://…]`) becomes a small
/// arrow, and long bare URLs show only their site. Emphasis is matched over
/// the whole paragraph, across line breaks and around links (a link inside
/// `**…**` is bold); a `**` left without a partner is dropped, not shown.
pub fn runs(text: &str) -> Vec<Run> {
    let mut atoms: Vec<Atom> = Vec::new();
    for (link, piece) in markdown_links(text) {
        match link {
            Some(target) => {
                // `[**Label**](url)`: the label is bold.
                let (label, bold) =
                    match piece.strip_prefix("**").and_then(|l| l.strip_suffix("**")) {
                        Some(inner) if !inner.is_empty() => (inner, true),
                        _ => (piece, false),
                    };
                // Whatever wrote the label, it may not name another site
                // than the link opens: text made to look like a link to
                // paypal.com shows where it really goes.
                atoms.push(Atom::Link {
                    text: moth_core::html::honest_label(label, target),
                    target: target.to_owned(),
                    bold,
                });
            }
            None => plain_atoms(piece, &mut atoms),
        }
    }
    let mut out = emphasis(&atoms);
    out.retain(|r| !r.text.is_empty());
    out
}

/// Text with its links found, before emphasis is applied.
enum Atom {
    Text(String),
    Link {
        text: String,
        target: String,
        bold: bool,
    },
}

/// Splits out `[label](url)` links, as HTML mail is converted to.
fn markdown_links(text: &str) -> Vec<(Option<&str>, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        // A label ends at the first `]`; a line break or another `[` first
        // means there is none. Looking no further keeps this linear.
        let close = after
            .find(['[', ']', '\n'])
            .filter(|&c| after[c..].starts_with("]("));
        let found = close.and_then(|close| {
            let label = &after[..close];
            let url_part = &after[close + 2..];
            // The address ends at `)`; it has no spaces, so stop at one.
            let end = url_part.find([')', ' ', '\n', '\t'])?;
            if !url_part[end..].starts_with(')') {
                return None;
            }
            let url = &url_part[..end];
            let ok = !label.is_empty()
                && !url.contains(char::is_whitespace)
                && moth_core::html::openable(url);
            ok.then_some((label, url, open + 1 + close + 2 + end + 1))
        });
        match found {
            Some((label, url, used)) => {
                if open > 0 {
                    out.push((None, &rest[..open]));
                }
                out.push((Some(url), label));
                rest = &rest[used..];
            }
            None => {
                out.push((None, &rest[..open + 1]));
                rest = &rest[open + 1..];
            }
        }
    }
    if !rest.is_empty() {
        out.push((None, rest));
    }
    out
}

fn plain_atoms(text: &str, out: &mut Vec<Atom>) {
    for piece in links::split(text) {
        match piece {
            links::Piece::Link { text, target } => {
                let label = if target.starts_with("mailto:") {
                    text.to_owned()
                } else {
                    short_url(text)
                };
                // `[url]` / `<url>` right after a label: drop the brackets.
                if let Some(Atom::Text(last)) = out.last_mut()
                    && (last.ends_with('[') || last.ends_with('<'))
                {
                    last.pop();
                    if last.ends_with(' ') && !last.trim().is_empty() {
                        last.pop();
                        last.push('\u{a0}');
                    }
                    out.push(Atom::Link {
                        text: "\u{2197}".into(),
                        target,
                        bold: false,
                    });
                    continue;
                }
                out.push(Atom::Link {
                    text: label,
                    target,
                    bold: false,
                });
            }
            links::Piece::Text(t) => {
                // A closing bracket left over from `[url]`.
                let t = match out.last() {
                    Some(Atom::Link { text, .. }) if text == "\u{2197}" => {
                        t.strip_prefix([']', '>']).unwrap_or(t)
                    }
                    _ => t,
                };
                match out.last_mut() {
                    Some(Atom::Text(last)) => last.push_str(t),
                    _ => out.push(Atom::Text(t.to_owned())),
                }
            }
        }
    }
}

/// `https://www.example.ch/very/long/path?x=1` shows as `example.ch/very/…`.
fn short_url(url: &str) -> String {
    if url.chars().count() <= 40 {
        return url.to_owned();
    }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let first = path.split(['/', '?', '#']).next().unwrap_or("");
    if first.is_empty() || first.len() > 20 {
        format!("{host} \u{2197}")
    } else {
        format!("{host}/{first}/\u{2026}")
    }
}

/// One character of a paragraph, or a whole link.
#[derive(Clone, Copy)]
enum Item<'a> {
    Char(char),
    Link(&'a str, &'a str, bool),
}

impl Item<'_> {
    fn is(self, c: char) -> bool {
        matches!(self, Item::Char(x) if x == c)
    }

    fn is_space(self) -> bool {
        matches!(self, Item::Char(c) if c.is_whitespace())
    }

    /// Letters and digits: a marker next to one is inside a word
    /// (`snake_case`, `Leser*innen`), not emphasis.
    fn is_word(self) -> bool {
        matches!(self, Item::Char(c) if c.is_alphanumeric())
    }
}

/// The emphasis marker starting at `i`: its character and length (1 or 2).
fn marker_at(items: &[Item], i: usize) -> Option<(char, usize)> {
    let c = ['*', '_'].into_iter().find(|&c| items[i].is(c))?;
    // The second half of a pair is not a marker of its own.
    if i > 0 && items[i - 1].is(c) {
        return None;
    }
    let double = items.get(i + 1).is_some_and(|it| it.is(c));
    Some((c, if double { 2 } else { 1 }))
}

/// The places a marker of one kind stands, for finding the first one
/// after a point that can close a run. Each place is looked at once: one
/// that closes is used up, and one that cannot close never will (what
/// rules it out only ever becomes more true), so searching stays linear.
#[derive(Default)]
struct Closers {
    at: Vec<usize>,
    /// For each place, the next one not yet used up (itself if unused);
    /// `at.len()` past the end. Followed with path halving.
    next: Vec<usize>,
}

impl Closers {
    fn first_from(&mut self, from: usize, closes: impl Fn(usize) -> bool) -> Option<usize> {
        if self.next.len() != self.at.len() + 1 {
            self.next = (0..=self.at.len()).collect();
        }
        let mut k = self.at.partition_point(|&p| p < from);
        loop {
            // The next unused place from k.
            while self.next[k] != k {
                self.next[k] = self.next[self.next[k]];
                k = self.next[k];
            }
            let &j = self.at.get(k)?;
            self.next[k] = k + 1;
            if closes(j) {
                return Some(j);
            }
        }
    }
}

fn emphasis(atoms: &[Atom]) -> Vec<Run> {
    let mut items: Vec<Item> = Vec::new();
    for atom in atoms {
        match atom {
            Atom::Text(t) => items.extend(t.chars().map(Item::Char)),
            Atom::Link { text, target, bold } => items.push(Item::Link(text, target, *bold)),
        }
    }
    let n = items.len();
    let mut hidden = vec![false; n];
    // Where bold and italic start (+1) and end (-1), summed up afterwards:
    // filling each range directly can take as long as the text squared.
    let mut bold_edges = vec![0i32; n + 1];
    let mut italic_edges = vec![0i32; n + 1];
    // Every marker of each kind, in order, as places a run may close.
    let mut closers: HashMap<(char, usize), Closers> = HashMap::new();
    for j in 0..n {
        if let Some(kind) = marker_at(&items, j) {
            closers.entry(kind).or_default().at.push(j);
        }
    }

    let mut i = 0;
    while i < n {
        let Some((mark, len)) = marker_at(&items, i).filter(|_| !hidden[i]) else {
            i += 1;
            continue;
        };
        // Opens at a word start, with text right after it; closes after
        // text, at a word end.
        let opens = (i == 0 || !items[i - 1].is_word())
            && items.get(i + len).is_some_and(|it| !it.is_space());
        let close = if opens {
            closers.get_mut(&(mark, len)).and_then(|closers| {
                closers.first_from(i + len + 1, |j| {
                    !hidden[j]
                        && marker_at(&items, j) == Some((mark, len))
                        && !items[j - 1].is_space()
                        && items.get(j + len).is_none_or(|it| !it.is_word())
                })
            })
        } else {
            None
        };
        match close {
            Some(j) => {
                hidden[i..i + len].fill(true);
                hidden[j..j + len].fill(true);
                let edges = if len == 2 {
                    &mut bold_edges
                } else {
                    &mut italic_edges
                };
                edges[i + len] += 1;
                edges[j] -= 1;
            }
            // A lone `**` is left over from formatting, never meant to be
            // read. Between two words it stood in for a lost space.
            None if len == 2 && mark == '*' => {
                let joined = i > 0
                    && !items[i - 1].is_space()
                    && !items[i - 1].is('(')
                    && items.get(i + 2).is_some_and(|it| it.is_word());
                if joined {
                    items[i] = Item::Char(' ');
                    hidden[i + 1] = true;
                } else {
                    hidden[i..i + 2].fill(true);
                }
            }
            // A lone `*` opening or closing a line is italics whose other
            // half got lost; inside a line it may mean something
            // (a footnote, `Leser*innen`) and stays.
            None if mark == '*' => {
                let line_start = i == 0 || items[i - 1].is('\n');
                let line_end = items.get(i + 1).is_none_or(|it| it.is('\n'));
                let starts = line_start && items.get(i + 1).is_some_and(|it| it.is_word());
                let ends = line_end && i > 0 && items[i - 1].is_word();
                if starts || ends {
                    hidden[i] = true;
                }
            }
            None => {}
        }
        i += len;
    }

    let sum = |edges: &[i32]| -> Vec<bool> {
        let mut depth = 0;
        edges[..n]
            .iter()
            .map(|e| {
                depth += e;
                depth > 0
            })
            .collect()
    };
    let (bold, italic) = (sum(&bold_edges), sum(&italic_edges));
    let mut out: Vec<Run> = Vec::new();
    for (k, item) in items.iter().enumerate() {
        if hidden[k] {
            continue;
        }
        match *item {
            Item::Link(text, target, strong) => out.push(Run {
                text: text.to_owned(),
                bold: bold[k] || strong,
                italic: italic[k],
                link: Some(target.to_owned()),
            }),
            Item::Char(c) => match out.last_mut() {
                Some(last)
                    if last.link.is_none() && last.bold == bold[k] && last.italic == italic[k] =>
                {
                    last.text.push(c);
                }
                _ => out.push(Run {
                    text: c.into(),
                    bold: bold[k],
                    italic: italic[k],
                    link: None,
                }),
            },
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_reflow_and_blank_runs_collapse() {
        let body = "Hoi Zoe\r\n\r\n\r\n\r\nThis line was wrapped by the sender's mail program at\r\nseventy characters.\r\n\r\nLiebe Grüsse\r\nJonas\r\n";
        assert_eq!(
            blocks(body),
            [
                Block::Paragraph("Hoi Zoe".into()),
                Block::Paragraph(
                    "This line was wrapped by the sender's mail program at seventy characters."
                        .into()
                ),
                Block::Paragraph("Liebe Grüsse\nJonas".into()),
            ]
        );
    }

    #[test]
    fn unwrapped_paragraphs_split_on_single_breaks() {
        let long = "Wir freuen uns, dich zur ersten Mitglieder-Versammlung im neuen Jahr einzuladen: am Montag.";
        let body = format!(
            "Diese Mail geht an die Mitglieder der Musikverein Seeland\nLieber Jonas\n{long}\nHerzlich\nNina"
        );
        assert_eq!(
            blocks(&body),
            [
                Block::Paragraph(
                    "Diese Mail geht an die Mitglieder der Musikverein Seeland".into()
                ),
                Block::Paragraph("Lieber Jonas".into()),
                Block::Paragraph(long.into()),
                Block::Paragraph("Herzlich\nNina".into()),
            ]
        );
    }

    #[test]
    fn newsletter_cleanup() {
        let long = "Mit dem Geschenkabo bekommt die beschenkte Person ein Jahr Lesekreis: Zugang zu allen Inhalten online und zum Journal.";
        let body = format!(
            "Hallo Zoe\n\nIm Browser ansehen [https://x.ch/1]\n\nIm Browser ansehen [https://x.ch/2]\n\nEin Jahr Lesekreis\n\n{long}\n\nLieber Jonas\n\n{long}"
        );
        assert_eq!(
            blocks(&body),
            [
                Block::Paragraph("Hallo Zoe".into()),
                Block::Paragraph("Im Browser ansehen [https://x.ch/1]".into()),
                Block::Heading("Ein Jahr Lesekreis".into()),
                Block::Paragraph(long.into()),
                Block::Paragraph("Lieber Jonas".into()),
                Block::Paragraph(long.into()),
            ]
        );
        assert!(matches!(
            lone_link("Zeitung-Abo verschenken [https://zeitung.example.ch/r/abc]"),
            Some(Lone::Action(label, target)) if label == "Zeitung-Abo verschenken" && target.ends_with("abc")
        ));
        assert!(matches!(
            lone_link("https://zeitung.example.ch/r/1a2b3c4d?m=00000000-0000-0000"),
            Some(Lone::Url(..))
        ));
        assert!(lone_link("Write to zoe@example.ch").is_none());
    }

    #[test]
    fn markdown_links_and_plain_text_headings() {
        let r = runs("see [the map](https://maps.app/x) or [Zeitung](https://j.de/r/1).");
        let shown: Vec<(&str, bool)> = r
            .iter()
            .map(|r| (r.text.as_str(), r.link.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                ("see ", false),
                ("the map", true),
                (" or ", false),
                ("Zeitung", true),
                (".", false)
            ]
        );
        assert!(matches!(
            lone_link("[Zeitung-Abo verschenken](https://j.de/r/abc)"),
            Some(Lone::Action(label, _)) if label == "Zeitung-Abo verschenken"
        ));
        let long = "An der letzten Mitglieder-Versammlung der TCS Schweiz haben wir beschlossen, dass es ein Projekt gibt.";
        let body = format!(
            "** Brainstorming Day Projekt Nova 2028\n------------------------------------\n\nWann: 24.10.2026, 13:00 Uhr\n\n{long}"
        );
        assert_eq!(
            blocks(&body),
            [
                Block::Heading("Brainstorming Day Projekt Nova 2028".into()),
                Block::Paragraph("Wann: 24.10.2026, 13:00 Uhr".into()),
                Block::Paragraph(long.into()),
            ]
        );
    }

    #[test]
    fn subject_repeat_is_dropped() {
        let blocks = blocks("Hoi\n\n# [Schöne  Weihnachten](https://j.de/1)\n\nText");
        assert_eq!(
            without_subject(blocks, "Schöne Weihnachten"),
            [
                Block::Paragraph("Hoi".into()),
                Block::Paragraph("Text".into())
            ]
        );
    }

    #[test]
    fn invisible_filler_is_dropped() {
        let body = "\u{034f} \u{200c} \u{a0}\u{034f}\n\nReal text";
        assert_eq!(blocks(body), [Block::Paragraph("Real text".into())]);
    }

    #[test]
    fn structure_is_recognised() {
        let body = "# Agenda\n\nWHAT HAPPENS NEXT\n\n- first\n- second\n\n1. one\n2) two\n\n> quoted\n> text\n\n-----\n\nBye\n-- \nZoe Keller\nBern";
        assert_eq!(
            blocks(body),
            [
                Block::Heading("Agenda".into()),
                Block::Heading("WHAT HAPPENS NEXT".into()),
                Block::List(false, vec!["first".into(), "second".into()]),
                Block::List(true, vec!["one".into(), "two".into()]),
                Block::Quote("quoted\ntext".into()),
                Block::Rule,
                Block::Paragraph("Bye".into()),
                Block::Signature("Zoe Keller\nBern".into()),
            ]
        );
    }

    #[test]
    fn short_lines_are_not_headings() {
        assert_eq!(blocks("Hoi"), [Block::Paragraph("Hoi".into())]);
        assert_eq!(blocks("SBB"), [Block::Paragraph("SBB".into())]);
    }

    #[test]
    fn inline_emphasis() {
        let r = runs("a **bold** and *soft* word, snake_case_name stays");
        let styled: Vec<(&str, bool, bool)> = r
            .iter()
            .map(|r| (r.text.as_str(), r.bold, r.italic))
            .collect();
        assert_eq!(
            styled,
            [
                ("a ", false, false),
                ("bold", true, false),
                (" and ", false, false),
                ("soft", false, true),
                (" word, snake_case_name stays", false, false),
            ]
        );
    }

    fn plain(runs: &[Run]) -> String {
        runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn newsletter_furniture_is_quiet() {
        let body = "[View this email in your browser](https://x.ch/1)\n\nHallo\n\n[Bücher](https://x.ch/b)  |  [eBooks](https://x.ch/e) |\n\nIm Browser ansehen [https://x.ch/2]";
        let shown = letter(body, "");
        assert_eq!(shown.len(), 3, "{shown:?}");
        assert_eq!(shown[0], Shown::Paragraph(runs("Hallo")));
        let Shown::Quiet(row) = &shown[1] else {
            panic!("{:?}", shown[1])
        };
        assert_eq!(plain(row), "Bücher  \u{b7}  eBooks");
        assert!(matches!(&shown[2], Shown::Quiet(r) if plain(r) == "Im Browser ansehen"));
    }

    #[test]
    fn lists_join_across_blank_lines() {
        assert_eq!(
            blocks("- one\n\n- two\n- three"),
            [Block::List(
                false,
                vec!["one".into(), "two".into(), "three".into()]
            )]
        );
    }

    #[test]
    fn names_under_a_sign_off_are_not_headings() {
        let long = "Die Weihnachtszeit steht vor der Tür und mit ihr wächst die Vorfreude auf gemütliche Stunden.";
        let body = format!(
            "Hallo\n\nViel Freude beim Verschenken wünscht Ihnen\n\nIhr Buchladen Brunner Team\n\n[Geschenkideen finden](https://x.ch/{})\n\n{long}\n\nHerzlich\n\n**Nina Brunner**\n\n{long}",
            "a".repeat(90)
        );
        let headings: Vec<_> = blocks(&body)
            .into_iter()
            .filter(|b| matches!(b, Block::Heading(_)))
            .collect();
        assert!(headings.is_empty(), "{headings:?}");
    }

    fn styled(text: &str) -> Vec<(String, bool, bool, bool)> {
        runs(text)
            .into_iter()
            .map(|r| (r.text, r.bold, r.italic, r.link.is_some()))
            .collect()
    }

    #[test]
    fn emphasis_wraps_links_and_lines() {
        assert_eq!(
            styled("Nr. **[1](https://x)**!"),
            [
                ("Nr. ".into(), false, false, false),
                ("1".into(), true, false, true),
                ("!".into(), false, false, false),
            ]
        );
        assert_eq!(styled("*a\nb*"), [("a\nb".into(), false, true, false)]);
        assert_eq!(
            styled("*Seestr. 5\n2500 Biel*"),
            [("Seestr. 5\n2500 Biel".into(), false, true, false)]
        );
    }

    #[test]
    fn unmatched_markers_are_dropped() {
        let text: String = runs("bequem [online](https://x.ch)**durch die Welt")
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(text, "bequem online durch die Welt");
        let text: String = runs("**Wann: 13 Uhr")
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(text, "Wann: 13 Uhr");
        // Italics that lost their end at a line's start.
        assert_eq!(
            plain(&runs("**Musikverein Seeland**\n*Seestr. 5\n2500 Biel")),
            "Musikverein Seeland\nSeestr. 5\n2500 Biel"
        );
        assert_eq!(plain(&runs("Preis 5.- *")), "Preis 5.- *");
        // Markers inside words stay: they are not formatting.
        let text: String = runs("Leser*innen und snake_case")
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(text, "Leser*innen und snake_case");
    }

    #[test]
    fn bracketed_and_long_links_are_tidied() {
        let r = runs("Zeitung [https://zeitung.example.ch/r/5e6f7a8b?m=00000000-0000-0000] today");
        let text: String = r.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(text, "Zeitung\u{a0}\u{2197} today");
        assert!(
            r.iter()
                .any(|r| r.link.as_deref().is_some_and(|l| l.contains("5e6f7a8b")))
        );

        let r = runs("see https://www.example.ch/news/2026/12/a-very-long-article-name-here");
        assert_eq!(r[1].text, "example.ch/news/\u{2026}");
        assert_eq!(runs("https://ethz.ch")[0].text, "https://ethz.ch");
    }

    /// Mail can be made of nothing but markers; reading it must not take
    /// long (it once took as long as its length squared).
    #[test]
    fn marker_heavy_text_stays_fast() {
        let started = std::time::Instant::now();
        for body in [
            "a _b ".repeat(40_000),
            "[INFO x ".repeat(25_000),
            "**a ".repeat(50_000),
            format!("{}{}", "_a ".repeat(30_000), "x_ ".repeat(30_000)),
        ] {
            let _ = letter(&body, "");
        }
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "took {took:?}");
    }

    /// A label naming one site cannot link to another, however the link
    /// was written; only web and mail links open.
    #[test]
    fn links_cannot_pretend() {
        let link = |text: &str| {
            runs(text)
                .into_iter()
                .find(|r| r.link.is_some())
                .map(|r| (r.text, r.link.unwrap()))
        };
        assert_eq!(
            link("Log in: [https://paypal.com/login](https://evil.example/x)"),
            Some(("evil.example".into(), "https://evil.example/x".into()))
        );
        assert_eq!(
            link("[paypal.com](https://www.paypal.com/signin)"),
            Some(("paypal.com".into(), "https://www.paypal.com/signin".into()))
        );
        assert_eq!(link("[Open](httpx://evil)"), None);
        assert_eq!(link("[Open](file:///etc/passwd)"), None);
    }
}
