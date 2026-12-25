//! Lenient YAML lines, read by detection for workspace files such as
//! `pnpm-workspace.yaml`: block mappings by indentation, block and flow
//! sequences of scalars, skipping anchors, multi-line scalars and the rest
//! rather than failing the scan. There is no YAML dependency.

/// YAML as lines: indentation, then the text without its comment.
pub(crate) struct YamlLines {
    pub lines: Vec<YamlLine>,
}

#[derive(Clone, Debug)]
pub(crate) struct YamlLine {
    pub indent: usize,
    /// Without indentation, comment and trailing spaces.
    pub text: String,
}

impl YamlLine {
    pub fn is_list_item(&self) -> bool {
        self.text == "-" || self.text.starts_with("- ")
    }

    /// For `key: value` (or `key:`), the unquoted key and the raw value.
    pub fn key_value(&self) -> Option<(String, String)> {
        let body = if self.is_list_item() { self.text.get(2..).unwrap_or("") } else { self.text.as_str() };
        let (key_end, value_start) = match body.find(": ") {
            Some(index) => (index, index + 2),
            None if body.ends_with(':') => (body.len() - 1, body.len()),
            None => return None,
        };
        let key = body[..key_end].trim();
        if key.is_empty() || (key.contains(' ') && !key.starts_with('"') && !key.starts_with('\'')) {
            return None;
        }
        Some((unquoted(key).to_string(), body[value_start..].trim().to_string()))
    }
}

impl YamlLines {
    pub fn parse(text: &str) -> YamlLines {
        let lines = text
            .split('\n')
            .enumerate()
            .filter_map(|(offset, raw)| {
                let leading: &str = &raw[..raw.len() - raw.trim_start_matches([' ', '\t']).len()];
                let indent = leading.chars().map(|c| if c == '\t' { 2 } else { 1 }).sum();
                let text = yaml_stripping_comment(&raw[leading.len()..]).trim().to_string();
                let _ = offset;
                (!text.is_empty() && text != "---").then_some(YamlLine { indent, text })
            })
            .collect();
        YamlLines { lines }
    }

    /// The lines nested under the top-level `key:`.
    pub fn block(&self, key: &str) -> &[YamlLine] {
        let Some(start) =
            self.lines.iter().position(|line| line.indent == 0 && line.key_value().is_some_and(|(k, _)| k == key))
        else {
            return &[];
        };
        let end = self.lines[start + 1..]
            .iter()
            .position(|line| line.indent == 0 && !line.is_list_item())
            .map_or(self.lines.len(), |offset| start + 1 + offset);
        &self.lines[start + 1..end]
    }

    /// The scalars of a sequence: either a flow sequence value (`[a, b]`) or
    /// the `- item` lines that follow.
    pub fn sequence(value: &str, following: &[YamlLine]) -> Vec<String> {
        if let Some(inner) = value.strip_prefix('[') {
            let inner = inner.strip_suffix(']').unwrap_or(&inner[..inner.len().saturating_sub(1)]);
            return inner.split(',').map(|item| unquoted(item.trim()).to_string()).filter(|s| !s.is_empty()).collect();
        }
        let Some(first) = following.first() else { return Vec::new() };
        if !value.is_empty() || !first.is_list_item() {
            return Vec::new();
        }
        following
            .iter()
            .take_while(|line| line.indent == first.indent && line.is_list_item())
            .map(|line| unquoted(line.text.get(2..).unwrap_or("").trim()).to_string())
            .collect()
    }
}

pub(crate) fn unquoted(text: &str) -> &str {
    let mut chars = text.chars();
    match (chars.next(), text.chars().last()) {
        (Some(first), Some(last)) if text.len() >= 2 && (first == '"' || first == '\'') && last == first => {
            &text[1..text.len() - 1]
        }
        _ => text,
    }
}

/// A quote only opens a scalar (`key: "a # b"`, `[a, 'b']`), not inside one
/// (`echo it's # comment`); `\"` doesn't close a double-quoted one.
fn yaml_stripping_comment(text: &str) -> &str {
    if text.starts_with('#') {
        return "";
    }
    let mut quote: Option<char> = None;
    let mut is_escaped = false;
    let mut previous = ' ';
    for (index, c) in text.char_indices() {
        if let Some(open) = quote {
            if is_escaped {
                is_escaped = false;
            } else if open == '"' && c == '\\' {
                is_escaped = true;
            } else if c == open {
                quote = None;
            }
        } else if (c == '"' || c == '\'') && " [{,".contains(previous) {
            quote = Some(c);
        } else if c == '#' && previous == ' ' {
            return &text[..index];
        }
        previous = c;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_comments_stop_at_a_quote_only_where_a_scalar_starts() {
        let lines = YamlLines::parse("a: \"x # y\" # gone\nb: it's # gone\n# whole line\nc: 'q' # gone\n");
        let texts: Vec<&str> = lines.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["a: \"x # y\"", "b: it's", "c: 'q'"]);
    }

    #[test]
    fn reads_workspace_sequences() {
        let yaml = YamlLines::parse("packages:\n  - \"apps/*\"\n  - 'packages/**'\n");
        let block = yaml.block("packages");
        assert_eq!(YamlLines::sequence("", block), ["apps/*", "packages/**"]);
    }
}
