//! A1 notation: writing a sheet's range so that Google reads it as meant, and reading ranges in
//! the fake.

/// A range in A1 notation on a sheet, with the sheet's title in quotes, as Google asks for
/// titles with spaces or other characters: `a1("Sheet 1", "A1:B2")` is `'Sheet 1'!A1:B2`.
///
/// An empty range is the whole sheet, `'Sheet 1'`. A range that already names a sheet, such as
/// `Totals!A1`, is kept as it is. A quote in the title is doubled, as A1 notation writes it.
///
/// ```
/// use laravel_google_sheets_api::a1;
///
/// assert_eq!(a1("Sheet 1", "A1:B2"), "'Sheet 1'!A1:B2");
/// assert_eq!(a1("Sheet 1", ""), "'Sheet 1'");
/// assert_eq!(a1("Sheet 1", "Totals!A1"), "Totals!A1");
/// assert_eq!(a1("Bob's", "A:A"), "'Bob''s'!A:A");
/// ```
#[must_use]
pub fn a1(sheet: &str, range: &str) -> String {
    let range = range.trim();
    if range.is_empty() {
        return quote(sheet);
    }
    if range.contains('!') {
        return range.to_owned();
    }
    format!("{}!{range}", quote(sheet))
}

/// A sheet's title in single quotes, with its quotes doubled.
pub(crate) fn quote(sheet: &str) -> String {
    format!("'{}'", sheet.replace('\'', "''"))
}

/// A sheet's title as Google writes it in the ranges it answers with: as it is when it is a
/// plain word, and in quotes otherwise.
pub(crate) fn display_sheet(sheet: &str) -> String {
    let plain = !sheet.is_empty()
        && sheet
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
        && !sheet.starts_with(|character: char| character.is_ascii_digit())
        && parse_cells(sheet).is_err();

    if plain {
        sheet.to_owned()
    } else {
        quote(sheet)
    }
}

/// A range as Google writes it in its answers, such as `Sheet1!A1:C3`, from zero-based
/// bounds, both included.
pub(crate) fn display(sheet: &str, top: usize, left: usize, bottom: usize, right: usize) -> String {
    let start = format!("{}{}", column_letters(left), top + 1);
    let end = format!("{}{}", column_letters(right), bottom + 1);
    if start == end {
        format!("{}!{start}", display_sheet(sheet))
    } else {
        format!("{}!{start}:{end}", display_sheet(sheet))
    }
}

/// The letters of a zero-based column: `A` for 0, `Z` for 25, `AA` for 26.
pub(crate) fn column_letters(column: usize) -> String {
    let mut letters = Vec::new();
    let mut number = column + 1;
    while number > 0 {
        let remainder = (number - 1) % 26;
        letters.push(char::from(b'A' + u8::try_from(remainder).unwrap_or(0)));
        number = (number - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// A range in A1 notation, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parsed {
    /// The sheet's title, when the range names one.
    pub(crate) sheet: Option<String>,
    /// The cells, or `None` for the whole sheet.
    pub(crate) cells: Option<Cells>,
}

/// The cells of a range, zero-based. A bound that is `None` is open: the range runs to the
/// sheet's edge on that side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cells {
    pub(crate) top: Option<usize>,
    pub(crate) left: Option<usize>,
    pub(crate) bottom: Option<usize>,
    pub(crate) right: Option<usize>,
}

/// Read a range such as `'Sheet 1'!A1:B2`, `Sheet1`, `A:C`, `2:5` or `A3:C`. Text without a `!`
/// that isn't a range of cells is a sheet's title.
pub(crate) fn parse(text: &str) -> Result<Parsed, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("an empty range".to_owned());
    }

    if let Some(rest) = text.strip_prefix('\'') {
        let (sheet, after) = quoted(rest).ok_or_else(|| format!("unclosed quote in `{text}`"))?;
        return match after {
            "" => Ok(Parsed {
                sheet: Some(sheet),
                cells: None,
            }),
            after => match after.strip_prefix('!') {
                Some(cells) => Ok(Parsed {
                    sheet: Some(sheet),
                    cells: Some(parse_cells(cells)?),
                }),
                None => Err(format!("unexpected `{after}` after the sheet's title")),
            },
        };
    }

    match text.split_once('!') {
        Some((sheet, cells)) => Ok(Parsed {
            sheet: Some(sheet.to_owned()),
            cells: Some(parse_cells(cells)?),
        }),
        None => match parse_cells(text) {
            Ok(cells) => Ok(Parsed {
                sheet: None,
                cells: Some(cells),
            }),
            Err(_) => Ok(Parsed {
                sheet: Some(text.to_owned()),
                cells: None,
            }),
        },
    }
}

/// The title in quotes at the start of `text`, after its opening quote, and what follows the
/// closing quote.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut title = String::new();
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        if character == '\'' {
            if characters.peek().is_some_and(|(_, next)| *next == '\'') {
                characters.next();
                title.push('\'');
                continue;
            }
            return Some((title, &text[index + 1..]));
        }
        title.push(character);
    }
    None
}

/// Read `A1`, `A1:B2`, `A:B`, `1:2` or `A1:B`.
fn parse_cells(text: &str) -> Result<Cells, String> {
    let invalid = || format!("`{text}` isn't a range of cells");
    let (start, end) = match text.split_once(':') {
        Some((start, end)) => (start, Some(end)),
        None => (text, None),
    };
    let start = reference(start).ok_or_else(invalid)?;

    let Some(end) = end else {
        // A single cell; a column or a row on its own isn't a range.
        return match start {
            (Some(column), Some(row)) => Ok(Cells {
                top: Some(row),
                left: Some(column),
                bottom: Some(row),
                right: Some(column),
            }),
            _ => Err(invalid()),
        };
    };
    let end = reference(end).ok_or_else(invalid)?;

    let cells = match (start, end) {
        ((Some(left), Some(top)), (Some(right), Some(bottom))) => Cells {
            top: Some(top),
            left: Some(left),
            bottom: Some(bottom),
            right: Some(right),
        },
        ((Some(left), top), (Some(right), None)) => Cells {
            top,
            left: Some(left),
            bottom: None,
            right: Some(right),
        },
        ((None, Some(top)), (None, Some(bottom))) => Cells {
            top: Some(top),
            left: None,
            bottom: Some(bottom),
            right: None,
        },
        _ => return Err(invalid()),
    };

    let backwards = matches!((cells.left, cells.right), (Some(left), Some(right)) if right < left)
        || matches!((cells.top, cells.bottom), (Some(top), Some(bottom)) if bottom < top);
    if backwards {
        // Google reads `B2:A1` as `A1:B2`.
        return Ok(Cells {
            top: min(cells.top, cells.bottom),
            left: min(cells.left, cells.right),
            bottom: max(cells.top, cells.bottom),
            right: max(cells.left, cells.right),
        });
    }

    Ok(cells)
}

fn min(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn max(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    }
}

/// A cell, a column or a row: `B3` is `(Some(1), Some(2))`, `B` is `(Some(1), None)`, `3` is
/// `(None, Some(2))`. Dollar signs are allowed, as in `$B$3`.
fn reference(text: &str) -> Option<(Option<usize>, Option<usize>)> {
    let text = text.trim().replace('$', "");
    if text.is_empty() {
        return None;
    }
    let letters: String = text.chars().take_while(char::is_ascii_alphabetic).collect();
    let digits = &text[letters.len()..];
    if !digits.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }

    let column = if letters.is_empty() {
        None
    } else {
        if letters.len() > 3 {
            return None;
        }
        let number = letters
            .to_ascii_uppercase()
            .bytes()
            .fold(0_usize, |number, letter| {
                number * 26 + usize::from(letter - b'A') + 1
            });
        Some(number - 1)
    };
    let row = if digits.is_empty() {
        None
    } else {
        let number: usize = digits.parse().ok()?;
        if number == 0 {
            return None;
        }
        Some(number - 1)
    };

    Some((column, row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheets_range_is_written_as_the_php_package_builds_it_with_quotes() {
        assert_eq!(a1("Sheet1", ""), "'Sheet1'");
        assert_eq!(a1("Sheet 1", "A4"), "'Sheet 1'!A4");
        assert_eq!(a1("Sheet 1", "  A1:B2 "), "'Sheet 1'!A1:B2");
        assert_eq!(a1("Sheet 1", "'Other sheet'!C:C"), "'Other sheet'!C:C");
        assert_eq!(a1("it's", ""), "'it''s'");
    }

    #[test]
    fn columns_have_letters() {
        assert_eq!(column_letters(0), "A");
        assert_eq!(column_letters(25), "Z");
        assert_eq!(column_letters(26), "AA");
        assert_eq!(column_letters(701), "ZZ");
        assert_eq!(column_letters(702), "AAA");
    }

    #[test]
    fn ranges_are_read_in_every_form_google_takes() {
        let cells = |top, left, bottom, right| Cells {
            top,
            left,
            bottom,
            right,
        };

        assert_eq!(
            parse("'Sheet 1'!A1:B2").unwrap(),
            Parsed {
                sheet: Some("Sheet 1".to_owned()),
                cells: Some(cells(Some(0), Some(0), Some(1), Some(1)))
            }
        );
        assert_eq!(
            parse("Sheet1").unwrap(),
            Parsed {
                sheet: Some("Sheet1".to_owned()),
                cells: None
            }
        );
        assert_eq!(parse("'it''s'").unwrap().sheet.as_deref(), Some("it's"));
        assert_eq!(
            parse("A:C").unwrap().cells,
            Some(cells(None, Some(0), None, Some(2)))
        );
        assert_eq!(
            parse("Data!2:5").unwrap().cells,
            Some(cells(Some(1), None, Some(4), None))
        );
        assert_eq!(
            parse("A3:C").unwrap().cells,
            Some(cells(Some(2), Some(0), None, Some(2)))
        );
        assert_eq!(
            parse("$B$2").unwrap().cells,
            Some(cells(Some(1), Some(1), Some(1), Some(1)))
        );
        assert_eq!(
            parse("B2:A1").unwrap().cells,
            Some(cells(Some(0), Some(0), Some(1), Some(1)))
        );
        // A cell without a sheet is on the first sheet; a word is a sheet's title.
        assert_eq!(parse("A1").unwrap().sheet, None);
        assert_eq!(parse("Totals").unwrap().sheet.as_deref(), Some("Totals"));

        assert!(parse("'Sheet 1").is_err());
        assert!(parse("Sheet1!A0").is_err());
        assert!(parse("Sheet1!").is_err());
    }

    #[test]
    fn answers_quote_titles_that_arent_plain_words() {
        assert_eq!(display("Sheet1", 0, 0, 2, 2), "Sheet1!A1:C3");
        assert_eq!(display("Sheet 1", 3, 0, 3, 2), "'Sheet 1'!A4:C4");
        assert_eq!(display("A1", 0, 0, 0, 0), "'A1'!A1");
        assert_eq!(display("2024", 0, 0, 0, 1), "'2024'!A1:B1");
    }
}
