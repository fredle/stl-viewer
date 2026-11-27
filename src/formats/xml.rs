//! A small, fast XML tag scanner: enough for 3MF model files, which are
//! millions of `<vertex x=".." y=".." z=".."/>` tags. Namespace prefixes
//! are dropped from element and attribute names; text content is ignored.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    Close,
    /// `<tag ... />`
    Empty,
}

pub struct Scanner<'a> {
    s: &'a str,
    pos: usize,
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Scanner<'a> {
    pub fn new(s: &'a str) -> Self {
        Self { s, pos: 0 }
    }

    /// How far through the text, 0 to 1.
    pub fn fraction(&self) -> f32 {
        self.pos as f32 / self.s.len().max(1) as f32
    }

    /// The next element tag. `attrs` is cleared and filled with its
    /// attributes (raw values; see `unescape`).
    pub fn next(&mut self, attrs: &mut Vec<(&'a str, &'a str)>) -> Option<(&'a str, Kind)> {
        let b = self.s.as_bytes();
        loop {
            let start = self.pos + memchr(b'<', &b[self.pos..])?;
            let rest = &self.s[start..];
            if rest.starts_with("<!--") {
                self.pos = start + rest.find("-->").map_or(rest.len(), |i| i + 3);
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                self.pos = start + rest.find("]]>").map_or(rest.len(), |i| i + 3);
                continue;
            }
            if rest.starts_with("<?") || rest.starts_with("<!") {
                self.pos = start + rest.find('>').map_or(rest.len(), |i| i + 1);
                continue;
            }
            attrs.clear();
            let mut i = start + 1;
            let closing = b.get(i) == Some(&b'/');
            if closing {
                i += 1;
            }
            let name_start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'/' && b[i] != b'>' {
                i += 1;
            }
            let name = local(&self.s[name_start..i]);
            let mut kind = if closing { Kind::Close } else { Kind::Open };
            loop {
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= b.len() {
                    self.pos = b.len();
                    return Some((name, kind));
                }
                match b[i] {
                    b'>' => {
                        i += 1;
                        break;
                    }
                    b'/' => {
                        kind = Kind::Empty;
                        i += 1;
                    }
                    _ => {
                        let key_start = i;
                        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                            i += 1;
                        }
                        let key = local(&self.s[key_start..i]);
                        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'=') {
                            i += 1;
                        }
                        if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                            let quote = b[i];
                            let value_start = i + 1;
                            let end = memchr(quote, &b[value_start..]).map_or(b.len(), |e| value_start + e);
                            attrs.push((key, &self.s[value_start..end]));
                            i = (end + 1).min(b.len());
                        }
                    }
                }
            }
            self.pos = i;
            return Some((name, kind));
        }
    }
}

fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&c| c == needle)
}

pub fn attr<'a>(attrs: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Replaces the five predefined entities and numeric references.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") => u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32),
            _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Escapes text for an attribute value.
pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_tags_attributes_and_prefixes() {
        let text = r##"<?xml version="1.0"?><!-- note --><model unit='inch' xmlns:m="x"><m:color color="#FF0000"/><vertex x="1" y = "2" z="3" /></model>"##;
        let mut s = Scanner::new(text);
        let mut a = Vec::new();
        assert_eq!(s.next(&mut a), Some(("model", Kind::Open)));
        assert_eq!(attr(&a, "unit"), Some("inch"));
        assert_eq!(s.next(&mut a), Some(("color", Kind::Empty)));
        assert_eq!(attr(&a, "color"), Some("#FF0000"));
        assert_eq!(s.next(&mut a), Some(("vertex", Kind::Empty)));
        assert_eq!(attr(&a, "y"), Some("2"));
        assert_eq!(s.next(&mut a), Some(("model", Kind::Close)));
        assert_eq!(s.next(&mut a), None);
    }

    #[test]
    fn entities_round_trip() {
        assert_eq!(unescape("a &amp; b &lt;c&gt; &#65;&#x42;"), "a & b <c> AB");
        assert_eq!(unescape(&escape("<\"&\">")), "<\"&\">");
    }
}
