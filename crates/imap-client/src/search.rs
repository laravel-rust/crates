//! Search criteria: built by the query builder, written as an IMAP `SEARCH` program for a
//! server, and read back for the fake.

use std::fmt::Write as _;

use laravel::time::civil::Date;

use crate::error::Error;

/// One search key of IMAP's `SEARCH` command (RFC 3501, section 6.4.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Criterion {
    All,
    Answered,
    Deleted,
    Draft,
    Flagged,
    New,
    Old,
    Recent,
    Seen,
    Unanswered,
    Undeleted,
    Undraft,
    Unflagged,
    Unseen,
    Bcc(String),
    Body(String),
    Cc(String),
    From(String),
    Subject(String),
    Text(String),
    To(String),
    Keyword(String),
    Unkeyword(String),
    Before(Date),
    On(Date),
    Since(Date),
    Larger(u32),
    Smaller(u32),
    /// A UID set, such as `1,4:7`.
    Uid(String),
    /// A header field holding a string; an empty string matches every message with the field.
    Header(String, String),
    /// None of these hold.
    Not(Vec<Criterion>),
    /// One of the two lists holds.
    Or(Vec<Criterion>, Vec<Criterion>),
    /// All of these hold, written in parentheses.
    Group(Vec<Criterion>),
    /// Written as it is.
    Raw(String),
}

/// A piece of a command: text, or a string that has to go as a literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    Text(String),
    Literal(String),
}

/// A search program, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Program {
    pub(crate) segments: Vec<Segment>,
    /// Whether a string isn't ASCII, so the command needs `CHARSET UTF-8`.
    pub(crate) utf8: bool,
}

impl Program {
    /// The program as one line, with literals in the non-synchronizing form of `LITERAL+`.
    pub(crate) fn inline(&self) -> String {
        let mut line = String::new();
        if self.utf8 {
            line.push_str("CHARSET UTF-8 ");
        }
        for segment in &self.segments {
            match segment {
                Segment::Text(text) => line.push_str(text),
                Segment::Literal(value) => {
                    let _ = write!(line, "{{{}+}}\r\n{value}", value.len());
                }
            }
        }
        line
    }

    /// The program for people to read: strings in quotes, whatever they hold.
    pub(crate) fn display(&self) -> String {
        let mut line = String::new();
        for segment in &self.segments {
            match segment {
                Segment::Text(text) => line.push_str(text),
                Segment::Literal(value) => {
                    let _ = write!(
                        line,
                        "\"{}\"",
                        value.replace('\\', "\\\\").replace('"', "\\\"")
                    );
                }
            }
        }
        line
    }

    /// Whether the program needs a literal.
    pub(crate) fn has_literals(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| matches!(segment, Segment::Literal(_)))
    }
}

/// Write criteria as an IMAP search program. No criteria means every message.
pub(crate) fn render(criteria: &[Criterion]) -> Program {
    let mut writer = Writer::default();
    if criteria.is_empty() {
        writer.text("ALL");
    } else {
        writer.list(criteria);
    }
    writer.finish()
}

#[derive(Default)]
struct Writer {
    segments: Vec<Segment>,
    current: String,
    utf8: bool,
}

impl Writer {
    fn text(&mut self, text: &str) {
        self.current.push_str(text);
    }

    fn space(&mut self) {
        let after_text = !self.current.is_empty() && !self.current.ends_with(['(', ' ']);
        let after_literal = self.current.is_empty() && !self.segments.is_empty();
        if after_text || after_literal {
            self.current.push(' ');
        }
    }

    fn string(&mut self, value: &str) {
        if !value.is_ascii() {
            self.utf8 = true;
        }
        let quotable = value.bytes().all(|byte| (0x20..0x7f).contains(&byte));
        if quotable {
            self.current.push('"');
            for character in value.chars() {
                if matches!(character, '"' | '\\') {
                    self.current.push('\\');
                }
                self.current.push(character);
            }
            self.current.push('"');
        } else {
            self.segments
                .push(Segment::Text(std::mem::take(&mut self.current)));
            self.segments.push(Segment::Literal(value.to_owned()));
        }
    }

    fn list(&mut self, criteria: &[Criterion]) {
        for criterion in criteria {
            self.space();
            self.criterion(criterion);
        }
    }

    /// A list that stands as one key: alone, or in parentheses.
    fn key(&mut self, criteria: &[Criterion]) {
        match criteria {
            [] => self.text("ALL"),
            [single] if !matches!(single, Criterion::Raw(_)) => self.criterion(single),
            _ => {
                self.text("(");
                self.list(criteria);
                self.text(")");
            }
        }
    }

    fn criterion(&mut self, criterion: &Criterion) {
        let keyword = |writer: &mut Self, name: &str, value: &str| {
            writer.text(name);
            writer.text(" ");
            writer.string(value);
        };
        match criterion {
            Criterion::All => self.text("ALL"),
            Criterion::Answered => self.text("ANSWERED"),
            Criterion::Deleted => self.text("DELETED"),
            Criterion::Draft => self.text("DRAFT"),
            Criterion::Flagged => self.text("FLAGGED"),
            Criterion::New => self.text("NEW"),
            Criterion::Old => self.text("OLD"),
            Criterion::Recent => self.text("RECENT"),
            Criterion::Seen => self.text("SEEN"),
            Criterion::Unanswered => self.text("UNANSWERED"),
            Criterion::Undeleted => self.text("UNDELETED"),
            Criterion::Undraft => self.text("UNDRAFT"),
            Criterion::Unflagged => self.text("UNFLAGGED"),
            Criterion::Unseen => self.text("UNSEEN"),
            Criterion::Bcc(value) => keyword(self, "BCC", value),
            Criterion::Body(value) => keyword(self, "BODY", value),
            Criterion::Cc(value) => keyword(self, "CC", value),
            Criterion::From(value) => keyword(self, "FROM", value),
            Criterion::Subject(value) => keyword(self, "SUBJECT", value),
            Criterion::Text(value) => keyword(self, "TEXT", value),
            Criterion::To(value) => keyword(self, "TO", value),
            Criterion::Keyword(flag) => {
                self.text("KEYWORD ");
                self.text(&atom(flag));
            }
            Criterion::Unkeyword(flag) => {
                self.text("UNKEYWORD ");
                self.text(&atom(flag));
            }
            Criterion::Before(date) => self.text(&format!("BEFORE {}", imap_date(*date))),
            Criterion::On(date) => self.text(&format!("ON {}", imap_date(*date))),
            Criterion::Since(date) => self.text(&format!("SINCE {}", imap_date(*date))),
            Criterion::Larger(size) => self.text(&format!("LARGER {size}")),
            Criterion::Smaller(size) => self.text(&format!("SMALLER {size}")),
            Criterion::Uid(set) => {
                self.text("UID ");
                self.text(set);
            }
            Criterion::Header(name, value) => {
                self.text("HEADER ");
                self.string(name);
                self.text(" ");
                self.string(value);
            }
            Criterion::Not(criteria) => {
                self.text("NOT ");
                self.key(criteria);
            }
            Criterion::Or(left, right) => {
                self.text("OR ");
                self.key(left);
                self.text(" ");
                self.key(right);
            }
            Criterion::Group(criteria) => {
                self.text("(");
                self.list(criteria);
                self.text(")");
            }
            Criterion::Raw(raw) => self.text(raw.trim()),
        }
    }

    fn finish(mut self) -> Program {
        if !self.current.is_empty() {
            self.segments.push(Segment::Text(self.current));
        }
        self.segments
            .retain(|segment| !matches!(segment, Segment::Text(text) if text.is_empty()));
        Program {
            segments: self.segments,
            utf8: self.utf8,
        }
    }
}

/// A keyword as an atom: characters IMAP doesn't allow in atoms are dropped.
fn atom(flag: &str) -> String {
    flag.chars()
        .filter(|character| {
            character.is_ascii_graphic()
                && !matches!(character, '(' | ')' | '{' | '%' | '*' | '"' | '\\' | ']')
        })
        .collect()
}

/// A date as IMAP writes it in searches: `7-Dec-2026`.
pub(crate) fn imap_date(date: Date) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[usize::try_from(date.month() - 1).unwrap_or(0)];
    format!("{}-{month}-{}", date.day(), date.year())
}

/// Read a date written as IMAP writes it (`7-Dec-2026`), or as ISO 8601 (`2026-12-07`).
pub(crate) fn parse_date(value: &str) -> Option<Date> {
    let value = value.trim().trim_matches('"');
    if let Ok(date) = value.parse::<Date>() {
        return Some(date);
    }
    let mut parts = value.split(['-', ' ']);
    let day: i8 = parts.next()?.parse().ok()?;
    let month = parts.next()?.to_ascii_lowercase();
    let year: i16 = parts.next()?.parse().ok()?;
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|name| month.starts_with(name))?;
    let month = i8::try_from(month + 1).ok()?;
    Date::new(year, month, day).ok()
}

/// Read a search program back into criteria, for the fake.
pub(crate) fn parse(program: &str) -> Result<Vec<Criterion>, Error> {
    let tokens = tokenize(program)?;
    let mut parser = Parser {
        tokens,
        position: 0,
    };
    let mut criteria = Vec::new();
    while parser.position < parser.tokens.len() {
        criteria.push(parser.key()?);
    }
    Ok(criteria)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Atom(String),
    String(String),
    Open,
    Close,
}

fn tokenize(program: &str) -> Result<Vec<Token>, Error> {
    let mut tokens = Vec::new();
    let mut characters = program.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            ' ' | '\t' | '\r' | '\n' => {}
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            '"' => {
                let mut value = String::new();
                loop {
                    match characters.next() {
                        Some('\\') => value.extend(characters.next()),
                        Some('"') => break,
                        Some(character) => value.push(character),
                        None => {
                            return Err(Error::InvalidCriteria(format!(
                                "`{program}` has a quoted string that doesn't end"
                            )));
                        }
                    }
                }
                tokens.push(Token::String(value));
            }
            _ => {
                let mut value = String::from(character);
                while let Some(next) = characters.peek() {
                    if matches!(next, ' ' | '(' | ')' | '"') {
                        break;
                    }
                    value.extend(characters.next());
                }
                tokens.push(Token::Atom(value));
            }
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        self.position += 1;
        token
    }

    fn value(&mut self, key: &str) -> Result<String, Error> {
        match self.next() {
            Some(Token::Atom(value) | Token::String(value)) => Ok(value),
            _ => Err(Error::InvalidCriteria(format!("`{key}` needs a value"))),
        }
    }

    fn date(&mut self, key: &str) -> Result<Date, Error> {
        let value = self.value(key)?;
        parse_date(&value)
            .ok_or_else(|| Error::InvalidCriteria(format!("`{key} {value}` isn't a valid date")))
    }

    fn number(&mut self, key: &str) -> Result<u32, Error> {
        let value = self.value(key)?;
        value
            .parse()
            .map_err(|_| Error::InvalidCriteria(format!("`{key} {value}` needs a number")))
    }

    fn key(&mut self) -> Result<Criterion, Error> {
        let token = self
            .next()
            .ok_or_else(|| Error::InvalidCriteria("a search key is missing".to_owned()))?;
        let name = match token {
            Token::Open => {
                let mut group = Vec::new();
                loop {
                    match self.tokens.get(self.position) {
                        Some(Token::Close) => {
                            self.position += 1;
                            return Ok(Criterion::Group(group));
                        }
                        Some(_) => group.push(self.key()?),
                        None => {
                            return Err(Error::InvalidCriteria(
                                "a parenthesis isn't closed".to_owned(),
                            ));
                        }
                    }
                }
            }
            Token::Close => {
                return Err(Error::InvalidCriteria(
                    "a parenthesis isn't opened".to_owned(),
                ));
            }
            Token::String(value) => {
                return Err(Error::InvalidCriteria(format!(
                    "`\"{value}\"` isn't a search key"
                )));
            }
            Token::Atom(name) => name,
        };

        let upper = name.to_ascii_uppercase();
        Ok(match upper.as_str() {
            "ALL" => Criterion::All,
            "ANSWERED" => Criterion::Answered,
            "DELETED" => Criterion::Deleted,
            "DRAFT" => Criterion::Draft,
            "FLAGGED" => Criterion::Flagged,
            "NEW" => Criterion::New,
            "OLD" => Criterion::Old,
            "RECENT" => Criterion::Recent,
            "SEEN" => Criterion::Seen,
            "UNANSWERED" => Criterion::Unanswered,
            "UNDELETED" => Criterion::Undeleted,
            "UNDRAFT" => Criterion::Undraft,
            "UNFLAGGED" => Criterion::Unflagged,
            "UNSEEN" => Criterion::Unseen,
            "BCC" => Criterion::Bcc(self.value(&upper)?),
            "BODY" => Criterion::Body(self.value(&upper)?),
            "CC" => Criterion::Cc(self.value(&upper)?),
            "FROM" => Criterion::From(self.value(&upper)?),
            "SUBJECT" => Criterion::Subject(self.value(&upper)?),
            "TEXT" => Criterion::Text(self.value(&upper)?),
            "TO" => Criterion::To(self.value(&upper)?),
            "KEYWORD" => Criterion::Keyword(self.value(&upper)?),
            "UNKEYWORD" => Criterion::Unkeyword(self.value(&upper)?),
            "BEFORE" | "SENTBEFORE" => Criterion::Before(self.date(&upper)?),
            "ON" | "SENTON" => Criterion::On(self.date(&upper)?),
            "SINCE" | "SENTSINCE" => Criterion::Since(self.date(&upper)?),
            "LARGER" => Criterion::Larger(self.number(&upper)?),
            "SMALLER" => Criterion::Smaller(self.number(&upper)?),
            "UID" => Criterion::Uid(self.value(&upper)?),
            "HEADER" => {
                let field = self.value(&upper)?;
                Criterion::Header(field, self.value(&upper)?)
            }
            "NOT" => Criterion::Not(vec![self.key()?]),
            "OR" => {
                let left = self.key()?;
                Criterion::Or(vec![left], vec![self.key()?])
            }
            "CHARSET" => {
                self.value(&upper)?;
                return self.key();
            }
            _ => {
                return Err(Error::InvalidCriteria(format!(
                    "`{name}` isn't a search key the fake mailbox knows"
                )));
            }
        })
    }
}

/// Whether a UID or sequence number is in a set such as `1,4:7,10:*`. `*` is the highest
/// number in use.
pub(crate) fn in_set(set: &str, number: u32, highest: u32) -> bool {
    let bound = |part: &str| -> Option<u32> {
        if part == "*" {
            Some(highest)
        } else {
            part.trim().parse().ok()
        }
    };
    set.split(',').any(|part| match part.split_once(':') {
        Some((start, end)) => match (bound(start), bound(end)) {
            (Some(start), Some(end)) => (start.min(end)..=start.max(end)).contains(&number),
            _ => false,
        },
        None => bound(part) == Some(number),
    })
}

/// Numbers as a compact set: `1:3,5,9:10`.
pub(crate) fn sequence_set(numbers: &[u32]) -> String {
    let mut sorted = numbers.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut set = String::new();
    let mut index = 0;
    while index < sorted.len() {
        let start = sorted[index];
        let mut end = start;
        while index + 1 < sorted.len() && sorted[index + 1] == end + 1 {
            index += 1;
            end = sorted[index];
        }
        if !set.is_empty() {
            set.push(',');
        }
        if start == end {
            let _ = write!(set, "{start}");
        } else {
            let _ = write!(set, "{start}:{end}");
        }
        index += 1;
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i16, month: i8, day: i8) -> Date {
        Date::new(year, month, day).unwrap()
    }

    #[test]
    fn no_criteria_is_every_message() {
        assert_eq!(render(&[]).inline(), "ALL");
    }

    #[test]
    fn criteria_are_written_as_imap_search_keys() {
        let program = render(&[
            Criterion::Unseen,
            Criterion::From("jane@example.com".to_owned()),
            Criterion::Since(date(2026, 12, 7)),
            Criterion::Header("X-Spam-Flag".to_owned(), "NO".to_owned()),
            Criterion::Keyword("$Important".to_owned()),
            Criterion::Uid("1:5,9".to_owned()),
        ]);

        assert!(!program.utf8);
        assert_eq!(
            program.inline(),
            r#"UNSEEN FROM "jane@example.com" SINCE 7-Dec-2026 HEADER "X-Spam-Flag" "NO" KEYWORD $Important UID 1:5,9"#
        );
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        assert_eq!(
            render(&[Criterion::Subject(r#"say "hi" \o/"#.to_owned())]).inline(),
            r#"SUBJECT "say \"hi\" \\o/""#
        );
    }

    #[test]
    fn strings_outside_ascii_go_as_literals_with_a_charset() {
        let program = render(&[Criterion::Unseen, Criterion::Subject("Café".to_owned())]);

        assert!(program.utf8);
        assert!(program.has_literals());
        assert_eq!(
            program.segments,
            [
                Segment::Text("UNSEEN SUBJECT ".to_owned()),
                Segment::Literal("Café".to_owned())
            ]
        );
        assert_eq!(
            program.inline(),
            "CHARSET UTF-8 UNSEEN SUBJECT {5+}\r\nCafé"
        );
    }

    #[test]
    fn or_not_and_groups_are_parenthesized_when_needed() {
        let program = render(&[
            Criterion::Or(
                vec![Criterion::From("a@example.com".to_owned())],
                vec![
                    Criterion::From("b@example.com".to_owned()),
                    Criterion::Unseen,
                ],
            ),
            Criterion::Not(vec![Criterion::Deleted]),
            Criterion::Group(vec![Criterion::Seen, Criterion::Flagged]),
        ]);

        assert_eq!(
            program.inline(),
            r#"OR FROM "a@example.com" (FROM "b@example.com" UNSEEN) NOT DELETED (SEEN FLAGGED)"#
        );
    }

    #[test]
    fn programs_read_back_into_the_same_criteria() {
        let criteria = vec![
            Criterion::Unseen,
            Criterion::Subject("a \"b\"".to_owned()),
            Criterion::Before(date(2020, 1, 1)),
            Criterion::Not(vec![Criterion::From("x@example.com".to_owned())]),
            Criterion::Or(vec![Criterion::Seen], vec![Criterion::Flagged]),
            Criterion::Header("Message-ID".to_owned(), "<1@example.com>".to_owned()),
        ];

        assert_eq!(parse(&render(&criteria).inline()).unwrap(), criteria);
        assert_eq!(
            parse("X-Spam-Flag NO").unwrap_err(),
            Error::InvalidCriteria(
                "`X-Spam-Flag` isn't a search key the fake mailbox knows".to_owned()
            )
        );
    }

    #[test]
    fn dates_are_read_in_both_forms() {
        assert_eq!(parse_date("07-Dec-2026"), Some(date(2026, 12, 7)));
        assert_eq!(parse_date("7-dec-2026"), Some(date(2026, 12, 7)));
        assert_eq!(parse_date("2026-12-07"), Some(date(2026, 12, 7)));
        assert_eq!(parse_date("someday"), None);
        assert_eq!(imap_date(date(2026, 1, 31)), "31-Jan-2026");
    }

    #[test]
    fn sets_are_compact_and_can_be_matched() {
        assert_eq!(sequence_set(&[5, 1, 2, 3, 9, 10, 3]), "1:3,5,9:10");
        assert_eq!(sequence_set(&[7]), "7");
        assert!(in_set("1:3,5,9:*", 2, 12));
        assert!(in_set("1:3,5,9:*", 12, 12));
        assert!(!in_set("1:3,5,9:*", 4, 12));
        assert!(in_set("*", 12, 12));
    }
}
