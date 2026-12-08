//! Maskieren von Text in erzeugten XML-Nachrichten.

/// Maskiert `& < > " '` für Text und Attribute.
pub fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn maskiert() {
        assert_eq!(super::text("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
