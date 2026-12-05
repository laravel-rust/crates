//! Keys: the part of a short URL that identifies it.

use crate::Error;

/// The longest key the `url_key` column and a sensible URL can hold.
const MAX_KEY_LENGTH: usize = 191;

/// How many values two characters of `laravel::str::random` can have together.
const PAIRS: usize = 62 * 62;

/// A random key of this length, drawn evenly from the alphabet.
///
/// The randomness comes from `laravel::str::random`, which uses the operating system's secure
/// generator and returns letters and digits. Two of those make a number below 3844. Numbers
/// past the last whole multiple of the alphabet's size are thrown away, so that no character
/// is more likely than another.
pub(crate) fn random_key(alphabet: &[char], length: usize) -> String {
    let limit = PAIRS - PAIRS % alphabet.len();
    let mut key = String::with_capacity(length);

    while key.chars().count() < length {
        let random = laravel::str::random(2 * (length + 4));
        let digits: Vec<usize> = random.bytes().filter_map(digit).collect();

        for [first, second] in digits.as_chunks::<2>().0 {
            let number = first * 62 + second;

            if number < limit && key.chars().count() < length {
                key.push(alphabet[number % alphabet.len()]);
            }
        }
    }

    key
}

/// The position of a letter or digit among the 62 of them.
fn digit(byte: u8) -> Option<usize> {
    match byte {
        b'0'..=b'9' => Some(usize::from(byte - b'0')),
        b'A'..=b'Z' => Some(usize::from(byte - b'A') + 10),
        b'a'..=b'z' => Some(usize::from(byte - b'a') + 36),
        _ => None,
    }
}

/// Check a key someone chose. A key is one segment of a path, so it may only hold characters
/// that need no encoding there.
pub(crate) fn validate(key: &str) -> Result<(), Error> {
    let usable = !key.is_empty()
        && key.len() <= MAX_KEY_LENGTH
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.~".contains(character))
        && key.chars().any(|character| character != '.');

    if usable {
        Ok(())
    } else {
        Err(Error::InvalidKey(key.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_key_must_fit_in_a_path() {
        for key in [
            "a",
            "custom-key",
            "Summer_Sale.2027",
            "~me",
            "a.b",
            &"k".repeat(191),
        ] {
            assert_eq!(validate(key), Ok(()), "{key}");
        }

        for key in [
            "",
            ".",
            "..",
            "a/b",
            "a b",
            "a?b",
            "a#b",
            "a%20b",
            "ключ",
            &"k".repeat(192),
        ] {
            assert_eq!(
                validate(key),
                Err(Error::InvalidKey(key.to_owned())),
                "{key}"
            );
        }
    }

    #[test]
    fn a_random_key_has_the_length_and_the_alphabet_asked_for() {
        let alphabet: Vec<char> = "abcdefghjk".chars().collect();
        let mut seen = std::collections::HashSet::new();

        for length in [3, 5, 8, 64] {
            for _ in 0..40 {
                let key = random_key(&alphabet, length);

                assert_eq!(key.chars().count(), length);
                assert!(
                    key.chars().all(|character| alphabet.contains(&character)),
                    "{key}"
                );
                seen.extend(key.chars());
            }
        }

        // Thousands of characters were drawn, so every one of the ten came up.
        assert_eq!(seen.len(), alphabet.len());
    }

    #[test]
    fn letters_and_digits_have_62_positions() {
        let mut positions: Vec<usize> = (0..=u8::MAX).filter_map(digit).collect();
        positions.sort_unstable();

        assert_eq!(positions, (0..62).collect::<Vec<_>>());
    }
}
