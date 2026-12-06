//! Cutting a statement into tokens.
//!
//! The statements come from Laravel's query log, where every value is already a
//! placeholder, but hand-written SQL arrives too, so strings, numbers and comments are read
//! as well. Nothing here fails: text that fits no rule becomes [`Token::Other`].

/// One piece of a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token {
    /// A bare word: a keyword, or a name written without quotes.
    Word(String),
    /// A quoted name, without its quotes.
    Name(String),
    /// Something that stands for a value: a placeholder, a string or a number.
    Value,
    /// A statement in parentheses, once [`collapse`] has folded it into one token.
    Subquery,
    /// `...`, which laravel-observe writes for the rest of a list of placeholders.
    Ellipsis,
    /// `.`
    Dot,
    /// `,`
    Comma,
    /// `(`
    Open,
    /// `)`
    Close,
    /// `;`
    Semicolon,
    /// An operator, as written.
    Op(&'static str),
    /// A character that fits nothing else.
    Other(char),
}

impl Token {
    /// Whether this is the bare word `keyword`, in any case. A quoted name never is.
    pub(super) fn is(&self, keyword: &str) -> bool {
        matches!(self, Self::Word(word) if word.eq_ignore_ascii_case(keyword))
    }

    /// Whether this is one of the bare words `keywords`.
    pub(super) fn is_any(&self, keywords: &[&str]) -> bool {
        keywords.iter().any(|keyword| self.is(keyword))
    }

    /// Whether this is the operator `operator`.
    pub(super) fn is_op(&self, operator: &str) -> bool {
        matches!(self, Self::Op(found) if *found == operator)
    }

    /// The name this token spells, quoted or not.
    pub(super) fn name(&self) -> Option<&str> {
        match self {
            Self::Word(name) | Self::Name(name) => Some(name),
            _ => None,
        }
    }
}

/// Every operator the tokenizer knows, longest first, so that `<=` is not read as `<` and `=`.
const OPERATORS: [&str; 41] = [
    "!~~*", "<=>", "->>", "#>>", "!~~", "~~*", "!~*", "<>", "!=", "<=", ">=", "::", "||", "->",
    "#>", "@>", "<@", "&&", "~~", "~*", "!~", ":=", "<<", ">>", "==", "=", "<", ">", "+", "-", "*",
    "/", "%", "^", "&", "|", "~", "!", "@", "#", ":",
];

/// The letters that turn the string after them into a typed literal: `E'..'`, `x'ff'`,
/// `b'01'` and `N'..'`.
const STRING_PREFIXES: [&str; 4] = ["e", "x", "b", "n"];

fn starts_word(character: char) -> bool {
    character.is_alphabetic() || character == '_' || !character.is_ascii()
}

fn continues_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$' || !character.is_ascii()
}

/// Cut a statement into tokens. Comments are left out.
#[cfg(test)]
pub(super) fn tokenize(statement: &str) -> Vec<Token> {
    scan(statement).0
}

/// Cut a statement into tokens, and say whether it ends inside a quote or a comment, which
/// is what a statement that was cut off looks like.
pub(super) fn scan(statement: &str) -> (Vec<Token>, bool) {
    let characters: Vec<char> = statement.chars().collect();
    let mut tokens = Vec::new();
    let mut cut = false;
    let mut at = 0;
    // Where a quote or a comment ends. One that never closes takes the rest of the text.
    let mut closed = |end: Option<usize>| {
        end.unwrap_or_else(|| {
            cut = true;
            characters.len()
        })
    };

    while let Some(&character) = characters.get(at) {
        let next = characters.get(at + 1).copied();

        match character {
            _ if character.is_whitespace() => at += 1,
            // A `#` starts no comment here: it is an operator of PostgreSQL. Where it would
            // start one, on MySQL, Laravel has taken the comment out before recording.
            '-' if next == Some('-') => at = line_end(&characters, at),
            '/' if next == Some('*') => at = closed(comment_end(&characters, at)),
            '\'' => {
                at = closed(quoted_end(&characters, at, '\''));
                tokens.push(Token::Value);
            }
            '"' | '`' => {
                let end = closed(quoted_end(&characters, at, character));
                tokens.push(Token::Name(unquoted(&characters[at..end], character)));
                at = end;
            }
            '?' => {
                tokens.push(Token::Value);
                at += 1;
            }
            '$' => at = dollar(&characters, at, &mut tokens),
            ':' | '@' if next.is_some_and(|next| next.is_alphanumeric() || next == '_') => {
                // A named or numbered placeholder, `:name` or `:1`, or a variable, `@name`.
                at += 1;
                while characters.get(at).is_some_and(|more| continues_word(*more)) {
                    at += 1;
                }
                tokens.push(Token::Value);
            }
            '.' if next == Some('.') && characters.get(at + 2) == Some(&'.') => {
                tokens.push(Token::Ellipsis);
                at += 3;
            }
            '.' if next.is_some_and(|next| next.is_ascii_digit())
                && !matches!(
                    tokens.last(),
                    Some(Token::Word(_) | Token::Name(_) | Token::Close)
                ) =>
            {
                at = number_end(&characters, at);
                tokens.push(Token::Value);
            }
            '.' => {
                tokens.push(Token::Dot);
                at += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                at += 1;
            }
            '(' => {
                tokens.push(Token::Open);
                at += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                at += 1;
            }
            ';' => {
                tokens.push(Token::Semicolon);
                at += 1;
            }
            _ if character.is_ascii_digit() => {
                at = number_end(&characters, at);
                tokens.push(Token::Value);
            }
            _ if starts_word(character) => {
                let start = at;
                while characters.get(at).is_some_and(|more| continues_word(*more)) {
                    at += 1;
                }
                let word: String = characters[start..at].iter().collect();

                if characters.get(at) == Some(&'\'')
                    && STRING_PREFIXES
                        .iter()
                        .any(|prefix| word.eq_ignore_ascii_case(prefix))
                {
                    at = closed(quoted_end(&characters, at, '\''));
                    tokens.push(Token::Value);
                } else {
                    tokens.push(Token::Word(word));
                }
            }
            _ => match operator(&characters[at..]) {
                Some(found) => {
                    tokens.push(Token::Op(found));
                    at += found.chars().count();
                }
                None => {
                    tokens.push(Token::Other(character));
                    at += 1;
                }
            },
        }
    }

    (tokens, cut)
}

/// The operator the characters start with, the longest one that fits.
fn operator(characters: &[char]) -> Option<&'static str> {
    OPERATORS.into_iter().find(|operator| {
        operator.chars().count() <= characters.len()
            && operator
                .chars()
                .zip(characters)
                .all(|(expected, found)| expected == *found)
    })
}

/// Where the line that holds `from` ends.
fn line_end(characters: &[char], from: usize) -> usize {
    characters[from..]
        .iter()
        .position(|character| *character == '\n')
        .map_or(characters.len(), |length| from + length)
}

/// Where the block comment that starts at `from` ends, when it closes.
fn comment_end(characters: &[char], from: usize) -> Option<usize> {
    let mut at = from + 2;

    while at < characters.len() {
        if characters[at] == '*' && characters.get(at + 1) == Some(&'/') {
            return Some(at + 2);
        }
        at += 1;
    }

    None
}

/// Where the text quoted by `quote` at `from` ends, after its closing quote, when it
/// closes. A doubled quote is part of the text.
fn quoted_end(characters: &[char], from: usize, quote: char) -> Option<usize> {
    let mut at = from + 1;

    while at < characters.len() {
        if characters[at] == quote {
            if characters.get(at + 1) == Some(&quote) {
                at += 2;
                continue;
            }
            return Some(at + 1);
        }
        at += 1;
    }

    None
}

/// A quoted name without its quotes, with doubled quotes made single. A name that never
/// closes is everything after its opening quote.
fn unquoted(quoted: &[char], quote: char) -> String {
    let closed = quoted_end(quoted, 0, quote) == Some(quoted.len());
    let inner = &quoted[1..quoted.len() - usize::from(closed)];
    let mut name = String::with_capacity(inner.len());
    let mut at = 0;

    while at < inner.len() {
        name.push(inner[at]);
        at += if inner[at] == quote && inner.get(at + 1) == Some(&quote) {
            2
        } else {
            1
        };
    }

    name
}

/// Where the number that starts at `from` ends.
fn number_end(characters: &[char], from: usize) -> usize {
    let digits = |from: usize| {
        characters[from..]
            .iter()
            .take_while(|character| character.is_ascii_digit())
            .count()
    };

    if characters[from] == '0' && matches!(characters.get(from + 1), Some('x' | 'X' | 'b' | 'B')) {
        let length = characters[from + 2..]
            .iter()
            .take_while(|character| character.is_ascii_hexdigit())
            .count();
        return from + 2 + length;
    }

    let mut at = from + digits(from);
    if characters.get(at) == Some(&'.') && characters.get(at + 1) != Some(&'.') {
        at += 1;
        at += digits(at);
    }
    if matches!(characters.get(at), Some('e' | 'E')) {
        let sign = usize::from(matches!(characters.get(at + 1), Some('+' | '-')));
        let exponent = digits((at + 1 + sign).min(characters.len()));
        if exponent > 0 {
            at += 1 + sign + exponent;
        }
    }

    at
}

/// Read what starts with `$`: a placeholder such as `$1`, or a PostgreSQL string such as
/// `$$text$$` or `$tag$text$tag$`. Returns where it ends.
fn dollar(characters: &[char], from: usize, tokens: &mut Vec<Token>) -> usize {
    let digits = characters[from + 1..]
        .iter()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits > 0 {
        tokens.push(Token::Value);
        return from + 1 + digits;
    }

    let tag_length = characters[from + 1..]
        .iter()
        .take_while(|character| character.is_alphanumeric() || **character == '_')
        .count();
    let tag_end = from + 1 + tag_length;
    if characters.get(tag_end) == Some(&'$') {
        let tag = &characters[from..=tag_end];
        let body = &characters[tag_end + 1..];
        let closing = (0..body.len()).find(|start| body[*start..].starts_with(tag));

        if let Some(closing) = closing {
            tokens.push(Token::Value);
            return tag_end + 1 + closing + tag.len();
        }
    }

    tokens.push(Token::Other('$'));
    from + 1
}

/// The index of the `)` that closes the `(` at `open`.
pub(super) fn matching_close(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0_usize;

    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Open => depth += 1,
            Token::Close => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }

    None
}

/// The indexes of the tokens that sit outside every pair of parentheses.
pub(super) fn top_level(tokens: &[Token]) -> impl Iterator<Item = usize> + '_ {
    let mut depth = 0_usize;

    tokens.iter().enumerate().filter_map(move |(index, token)| {
        match token {
            Token::Open => {
                depth += 1;
                // The parenthesis itself is reported, what it holds is not.
                (depth == 1).then_some(index)
            }
            Token::Close => {
                depth = depth.saturating_sub(1);
                (depth == 0).then_some(index)
            }
            _ => (depth == 0).then_some(index),
        }
    })
}

/// Whether the parentheses of `tokens` pair up.
pub(super) fn balanced(tokens: &[Token]) -> bool {
    let mut depth = 0_i64;

    for token in tokens {
        match token {
            Token::Open => depth += 1,
            Token::Close => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }

    depth == 0
}

/// Whether the tokens inside a `(` start a statement: `select` or `with`, perhaps behind more
/// parentheses.
pub(super) fn starts_statement(inside: &[Token]) -> bool {
    inside
        .iter()
        .find(|token| **token != Token::Open)
        .is_some_and(|token| token.is_any(&["select", "with"]))
}

/// The tokens with every statement in parentheses folded into one [`Token::Subquery`], so
/// that what reads the outer statement never trips over the words of an inner one.
pub(super) fn collapse(tokens: &[Token]) -> Vec<Token> {
    let mut collapsed = Vec::with_capacity(tokens.len());
    let mut at = 0;

    while at < tokens.len() {
        if tokens[at] == Token::Open && starts_statement(&tokens[at + 1..]) {
            collapsed.push(Token::Subquery);
            // One that never closes takes the rest of the statement with it.
            at = matching_close(tokens, at).map_or(tokens.len(), |close| close + 1);
        } else {
            collapsed.push(tokens[at].clone());
            at += 1;
        }
    }

    collapsed
}
