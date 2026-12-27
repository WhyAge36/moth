//! Finds links in plain-text bodies: web addresses and mail addresses.

/// A piece of a body: plain text, or a link and where it goes.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Link { text: &'a str, target: String },
}

/// Splits `body` into text and links. Web links go to the browser; mail
/// addresses become `mailto:` targets.
pub fn split(body: &str) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut text_start = 0;
    let mut pos = 0;
    while pos < body.len() {
        // Links start at the beginning or after a delimiter.
        let at_boundary = body[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "<([{\"'".contains(c));
        if at_boundary && let Some((len, target)) = link_at(&body[pos..]) {
            if text_start < pos {
                pieces.push(Piece::Text(&body[text_start..pos]));
            }
            pieces.push(Piece::Link {
                text: &body[pos..pos + len],
                target,
            });
            pos += len;
            text_start = pos;
            continue;
        }
        pos += body[pos..].chars().next().map_or(1, char::len_utf8);
    }
    if text_start < body.len() {
        pieces.push(Piece::Text(&body[text_start..]));
    }
    pieces
}

/// A link at the start of `s`: its length and target.
fn link_at(s: &str) -> Option<(usize, String)> {
    let word_len = s
        .find(|c: char| c.is_whitespace() || "<>\"".contains(c))
        .unwrap_or(s.len());
    let word = trim_end(&s[..word_len]);
    let lower = word.to_ascii_lowercase();

    for scheme in ["https://", "http://"] {
        if lower.starts_with(scheme) && word.len() > scheme.len() {
            return Some((word.len(), word.to_owned()));
        }
    }
    if lower.starts_with("mailto:") && is_address(&word[7..]) {
        return Some((word.len(), word.to_owned()));
    }
    if lower.starts_with("www.") && word[4..].contains('.') {
        return Some((word.len(), format!("https://{word}")));
    }
    if is_address(word) {
        return Some((word.len(), format!("mailto:{word}")));
    }
    None
}

fn is_address(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    let ok = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    !local.is_empty()
        && local.chars().all(ok)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || ".-".contains(c))
}

/// Drops punctuation that ends a sentence rather than the link, and a
/// closing bracket without its opening one.
fn trim_end(mut word: &str) -> &str {
    loop {
        let Some(last) = word.chars().next_back() else {
            return word;
        };
        let unbalanced = |open: char, close: char| {
            last == close && word.matches(open).count() < word.matches(close).count()
        };
        if ".,;:!?'*".contains(last)
            || unbalanced('(', ')')
            || unbalanced('[', ']')
            || unbalanced('{', '}')
        {
            word = &word[..word.len() - last.len_utf8()];
        } else {
            return word;
        }
    }
}

/// Opens a web link in the default browser.
pub fn open(target: &str) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    if let Err(e) = std::process::Command::new(program).arg(target).spawn() {
        eprintln!("moth: could not open {target}: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(body: &str) -> Vec<(&str, String)> {
        split(body)
            .into_iter()
            .filter_map(|p| match p {
                Piece::Link { text, target } => Some((text, target)),
                Piece::Text(_) => None,
            })
            .collect()
    }

    #[test]
    fn finds_web_and_mail_links() {
        let body = "See https://musikverein-seeland.ch/dv, (www.ethz.ch) or write to info@musikverein-seeland.ch.";
        assert_eq!(
            links(body),
            [
                (
                    "https://musikverein-seeland.ch/dv",
                    "https://musikverein-seeland.ch/dv".into()
                ),
                ("www.ethz.ch", "https://www.ethz.ch".into()),
                (
                    "info@musikverein-seeland.ch",
                    "mailto:info@musikverein-seeland.ch".into()
                ),
            ]
        );
    }

    #[test]
    fn keeps_balanced_brackets_and_angle_links() {
        assert_eq!(
            links("<https://en.wikipedia.org/wiki/Moth_(disambiguation)>")[0].0,
            "https://en.wikipedia.org/wiki/Moth_(disambiguation)"
        );
    }

    #[test]
    fn text_is_kept_whole() {
        let body = "Grüsse, Zoë – mail zoe@example.ch!";
        let joined: String = split(body)
            .iter()
            .map(|p| match p {
                Piece::Text(t) => *t,
                Piece::Link { text, .. } => text,
            })
            .collect();
        assert_eq!(joined, body);
    }

    #[test]
    fn ignores_non_links() {
        assert!(links("a@b, user@localhost, http:// and x@y.z.").len() == 1);
        assert!(links("not-an@address@twice.ch").is_empty());
    }
}
