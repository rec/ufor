use super::DirectorySelection;

/// Filter host-supplied relative paths with case-sensitive shell patterns.
///
/// Matching considers the complete path and the path beneath the selected
/// directory. The caller enumerates files and supplies normalized path strings.
pub fn resolve_selection<'a>(
    selection: &DirectorySelection,
    candidates: &'a [impl AsRef<str>],
) -> Vec<&'a str> {
    let prefix = format!("{}/", selection.directory.trim_end_matches('/'));
    let include: Vec<_> = selection
        .include
        .iter()
        .map(|pattern| compile(pattern))
        .collect();
    let exclude: Vec<_> = selection
        .exclude
        .iter()
        .map(|pattern| compile(pattern))
        .collect();
    let mut result = Vec::new();
    for candidate in candidates {
        let path = candidate.as_ref();
        let Some(relative) = path.strip_prefix(&prefix) else {
            continue;
        };
        if path.starts_with('/')
            || path.split('/').any(|component| component == "..")
            || relative.is_empty()
            || !selection.recursive && relative.contains('/')
        {
            continue;
        }
        let matched = |pattern: &Vec<Token>| matches(pattern, relative) || matches(pattern, path);
        if !exclude.iter().any(matched) && include.iter().any(matched) {
            result.push(path);
        }
    }
    result.sort_unstable();
    result
}

enum Token {
    Star,
    Any,
    Literal(char),
    Class {
        inverted: bool,
        ranges: Vec<(char, char)>,
    },
}

fn compile(pattern: &str) -> Vec<Token> {
    let chars: Vec<_> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        index += 1;
        match character {
            '*' => {
                if !matches!(tokens.last(), Some(Token::Star)) {
                    tokens.push(Token::Star);
                }
            }
            '?' => tokens.push(Token::Any),
            '[' => {
                let inverted = chars.get(index) == Some(&'!');
                let start = index + usize::from(inverted);
                let after_first = start + usize::from(chars.get(start) == Some(&']'));
                let close = chars
                    .get(after_first..)
                    .and_then(|rest| rest.iter().position(|c| *c == ']'));
                if let Some(end) = close.map(|position| after_first + position) {
                    let mut ranges = Vec::new();
                    let mut next = start;
                    while next < end {
                        let first = chars[next];
                        if next + 2 < end && chars[next + 1] == '-' {
                            let last = chars[next + 2];
                            if first <= last {
                                ranges.push((first, last));
                            }
                            next += 3;
                        } else {
                            ranges.push((first, first));
                            next += 1;
                        }
                    }
                    tokens.push(Token::Class { inverted, ranges });
                    index = end + 1;
                } else {
                    tokens.push(Token::Literal(character));
                }
            }
            _ => tokens.push(Token::Literal(character)),
        }
    }
    tokens
}

fn matches(pattern: &[Token], path: &str) -> bool {
    // Each entry represents a matching prefix of the pattern. A star can
    // consume the current character or match zero characters after a prefix.
    let mut row = vec![false; pattern.len() + 1];
    row[0] = true;
    for (index, token) in pattern.iter().enumerate() {
        row[index + 1] = row[index] && matches!(token, Token::Star);
    }
    for character in path.chars() {
        let mut previous = row[0];
        row[0] = false;
        for (index, token) in pattern.iter().enumerate() {
            let next = match token {
                Token::Star => row[index] || row[index + 1],
                Token::Any => previous,
                Token::Literal(literal) => previous && character == *literal,
                Token::Class { inverted, ranges } => {
                    previous
                        && *inverted
                            != ranges
                                .iter()
                                .any(|&(start, end)| (start..=end).contains(&character))
                }
            };
            previous = row[index + 1];
            row[index + 1] = next;
        }
    }
    row[pattern.len()]
}
