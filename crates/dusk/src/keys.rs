//! Keys: their names in Dusk's `{name}` syntax, and the key events Chrome needs for them.

/// The CDP modifier bits.
pub(crate) const ALT: i64 = 1;
pub(crate) const CONTROL: i64 = 2;
pub(crate) const META: i64 = 4;
pub(crate) const SHIFT: i64 = 8;

/// A key as Chrome's `Input.dispatchKeyEvent` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    /// The `key` of the DOM event, such as `Enter` or `a`.
    pub(crate) key: String,
    /// The `code` of the DOM event, such as `Enter` or `KeyA`.
    pub(crate) code: String,
    /// The legacy `keyCode`.
    pub(crate) key_code: i64,
    /// The text the key types, if it types any.
    pub(crate) text: Option<String>,
    /// 1 for keys on the left, 3 for the numeric keypad.
    pub(crate) location: i64,
    /// The modifier bit the key holds while it is down.
    pub(crate) modifier: i64,
}

impl Key {
    fn special(key: &str, code: &str, key_code: i64) -> Self {
        Self {
            key: key.to_owned(),
            code: code.to_owned(),
            key_code,
            text: None,
            location: 0,
            modifier: 0,
        }
    }

    fn typing(key: &str, code: &str, key_code: i64, text: &str) -> Self {
        Self {
            text: Some(text.to_owned()),
            ..Self::special(key, code, key_code)
        }
    }

    fn modifier(key: &str, code: &str, key_code: i64, modifier: i64) -> Self {
        Self {
            location: 1,
            modifier,
            ..Self::special(key, code, key_code)
        }
    }

    fn keypad(key: &str, code: &str, key_code: i64) -> Self {
        Self {
            location: 3,
            ..Self::typing(key, code, key_code, key)
        }
    }

    /// The key that types `character` on a US keyboard.
    pub(crate) fn character(character: char) -> Self {
        let text = character.to_string();
        let (code, key_code): (String, i64) = match character {
            'a'..='z' | 'A'..='Z' => {
                let upper = character.to_ascii_uppercase();
                (format!("Key{upper}"), i64::from(u32::from(upper)))
            }
            '0'..='9' => (format!("Digit{character}"), i64::from(u32::from(character))),
            ')' => ("Digit0".to_owned(), 48),
            '!' => ("Digit1".to_owned(), 49),
            '@' => ("Digit2".to_owned(), 50),
            '#' => ("Digit3".to_owned(), 51),
            '$' => ("Digit4".to_owned(), 52),
            '%' => ("Digit5".to_owned(), 53),
            '^' => ("Digit6".to_owned(), 54),
            '&' => ("Digit7".to_owned(), 55),
            '*' => ("Digit8".to_owned(), 56),
            '(' => ("Digit9".to_owned(), 57),
            ' ' => ("Space".to_owned(), 32),
            '-' | '_' => ("Minus".to_owned(), 189),
            '=' | '+' => ("Equal".to_owned(), 187),
            '[' | '{' => ("BracketLeft".to_owned(), 219),
            ']' | '}' => ("BracketRight".to_owned(), 221),
            '\\' | '|' => ("Backslash".to_owned(), 220),
            ';' | ':' => ("Semicolon".to_owned(), 186),
            '\'' | '"' => ("Quote".to_owned(), 222),
            ',' | '<' => ("Comma".to_owned(), 188),
            '.' | '>' => ("Period".to_owned(), 190),
            '/' | '?' => ("Slash".to_owned(), 191),
            '`' | '~' => ("Backquote".to_owned(), 192),
            '\n' | '\r' => return Self::typing("Enter", "Enter", 13, "\r"),
            '\t' => return Self::special("Tab", "Tab", 9),
            _ => (String::new(), 0),
        };

        Self {
            key: text.clone(),
            code,
            key_code,
            text: Some(text),
            location: 0,
            modifier: 0,
        }
    }

    /// The key Dusk calls `name`, as in `{enter}`, in any letter case.
    pub(crate) fn named(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase().replace(['_', '-', ' '], "");
        Some(match name.as_str() {
            "cancel" => Self::special("Cancel", "Abort", 3),
            "help" => Self::special("Help", "Help", 6),
            "backspace" => Self::special("Backspace", "Backspace", 8),
            "tab" => Self::special("Tab", "Tab", 9),
            "clear" => Self::special("Clear", "Numpad5", 12),
            "return" | "enter" => Self::typing("Enter", "Enter", 13, "\r"),
            "shift" | "leftshift" => Self::modifier("Shift", "ShiftLeft", 16, SHIFT),
            "control" | "ctrl" | "leftcontrol" => {
                Self::modifier("Control", "ControlLeft", 17, CONTROL)
            }
            "alt" | "leftalt" | "option" => Self::modifier("Alt", "AltLeft", 18, ALT),
            "meta" | "command" | "cmd" => Self::modifier("Meta", "MetaLeft", 91, META),
            "pause" => Self::special("Pause", "Pause", 19),
            "escape" | "esc" => Self::special("Escape", "Escape", 27),
            "space" => Self::typing(" ", "Space", 32, " "),
            "pageup" => Self::special("PageUp", "PageUp", 33),
            "pagedown" => Self::special("PageDown", "PageDown", 34),
            "end" => Self::special("End", "End", 35),
            "home" => Self::special("Home", "Home", 36),
            "left" | "arrowleft" => Self::special("ArrowLeft", "ArrowLeft", 37),
            "up" | "arrowup" => Self::special("ArrowUp", "ArrowUp", 38),
            "right" | "arrowright" => Self::special("ArrowRight", "ArrowRight", 39),
            "down" | "arrowdown" => Self::special("ArrowDown", "ArrowDown", 40),
            "insert" => Self::special("Insert", "Insert", 45),
            "delete" => Self::special("Delete", "Delete", 46),
            "semicolon" => Self::typing(";", "Semicolon", 186, ";"),
            "equals" => Self::typing("=", "Equal", 187, "="),
            "multiply" => Self::keypad("*", "NumpadMultiply", 106),
            "add" => Self::keypad("+", "NumpadAdd", 107),
            "separator" => Self::keypad(",", "NumpadComma", 108),
            "subtract" => Self::keypad("-", "NumpadSubtract", 109),
            "decimal" => Self::keypad(".", "NumpadDecimal", 110),
            "divide" => Self::keypad("/", "NumpadDivide", 111),
            _ => {
                if let Some(digit) = name.strip_prefix("numpad")
                    && let Ok(digit) = digit.parse::<u8>()
                    && digit <= 9
                {
                    return Some(Self::keypad(
                        &digit.to_string(),
                        &format!("Numpad{digit}"),
                        96 + i64::from(digit),
                    ));
                }
                if let Some(number) = name.strip_prefix('f')
                    && let Ok(number) = number.parse::<u8>()
                    && (1..=12).contains(&number)
                {
                    let key = format!("F{number}");
                    return Some(Self::special(&key, &key, 111 + i64::from(number)));
                }
                return None;
            }
        })
    }

    /// This key as it types with `modifiers` held: Shift types capital letters, and Control,
    /// Alt or Meta type nothing.
    pub(crate) fn with_modifiers(mut self, modifiers: i64) -> Self {
        if modifiers & (CONTROL | ALT | META) != 0 {
            self.text = None;
        } else if modifiers & SHIFT != 0
            && let Some(text) = &self.text
            && text.chars().all(|character| character.is_ascii_lowercase())
        {
            let upper = text.to_ascii_uppercase();
            self.key.clone_from(&upper);
            self.text = Some(upper);
        }
        self
    }
}

/// One thing to do with the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stroke {
    /// Press a key down.
    Down(Key),
    /// Let a key up.
    Up(Key),
}

/// The keystrokes for one of `keys`' groups. A group types its text, and `{name}` presses the key
/// of that name. Modifier keys at the start of a group, such as `{shift}` in `{shift}taylor`,
/// are held while the rest of the group types. A group of keys alone, such as `{enter}`,
/// presses them one after another.
pub(crate) fn strokes(group: &str) -> Vec<Stroke> {
    let tokens = tokenize(group);

    let held: Vec<Key> = tokens
        .iter()
        .map_while(|token| match token {
            Token::Key(key) if key.modifier != 0 => Some(key.clone()),
            _ => None,
        })
        .collect();
    let rest = &tokens[held.len()..];

    // A group of modifiers alone presses and lets go of each of them.
    if rest.is_empty() {
        return held
            .into_iter()
            .flat_map(|key| [Stroke::Down(key.clone()), Stroke::Up(key)])
            .collect();
    }

    let modifiers = held.iter().fold(0, |bits, key| bits | key.modifier);
    let mut strokes: Vec<Stroke> = held.iter().cloned().map(Stroke::Down).collect();
    for token in rest {
        match token {
            Token::Key(key) => {
                let key = key.clone().with_modifiers(modifiers);
                strokes.push(Stroke::Down(key.clone()));
                strokes.push(Stroke::Up(key));
            }
            Token::Text(text) => {
                for character in text.chars() {
                    let key = Key::character(character).with_modifiers(modifiers);
                    strokes.push(Stroke::Down(key.clone()));
                    strokes.push(Stroke::Up(key));
                }
            }
        }
    }
    strokes.extend(held.into_iter().rev().map(Stroke::Up));

    strokes
}

/// The keystrokes that type `text` as it is, braces included.
pub(crate) fn typing(text: &str) -> Vec<Stroke> {
    text.chars()
        .flat_map(|character| {
            let key = Key::character(character);
            [Stroke::Down(key.clone()), Stroke::Up(key)]
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Key(Key),
    Text(String),
}

/// Split a group into its `{name}` keys and the text between them. Braces around a name that
/// isn't a key are typed as they are.
fn tokenize(group: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut rest = group;

    while let Some(start) = rest.find('{') {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        let name = &rest[start + 1..start + length];
        text.push_str(&rest[..start]);
        if let Some(key) = Key::named(name) {
            if !text.is_empty() {
                tokens.push(Token::Text(std::mem::take(&mut text)));
            }
            tokens.push(Token::Key(key));
        } else {
            text.push_str(&rest[start..=start + length]);
        }
        rest = &rest[start + length + 1..];
    }
    text.push_str(rest);
    if !text.is_empty() {
        tokens.push(Token::Text(text));
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(strokes: &[Stroke]) -> Vec<String> {
        strokes
            .iter()
            .map(|stroke| match stroke {
                Stroke::Down(key) => format!("+{}", key.key),
                Stroke::Up(key) => format!("-{}", key.key),
            })
            .collect()
    }

    #[test]
    fn named_keys_are_found_in_any_letter_case() {
        assert_eq!(Key::named("ENTER").unwrap().key_code, 13);
        assert_eq!(Key::named("arrow_left").unwrap().key, "ArrowLeft");
        assert_eq!(Key::named("command").unwrap().modifier, META);
        assert_eq!(Key::named("f12").unwrap().key_code, 123);
        assert_eq!(Key::named("numpad7").unwrap().code, "Numpad7");
        assert!(Key::named("numpad10").is_none());
        assert!(Key::named("taylor").is_none());
    }

    #[test]
    fn a_key_alone_is_pressed() {
        assert_eq!(keys(&strokes("{enter}")), ["+Enter", "-Enter"]);
    }

    #[test]
    fn leading_modifiers_are_held_while_the_rest_types() {
        assert_eq!(
            keys(&strokes("{shift}ab")),
            ["+Shift", "+A", "-A", "+B", "-B", "-Shift"]
        );
        let control = strokes("{control}{shift}k");
        assert_eq!(
            keys(&control),
            ["+Control", "+Shift", "+k", "-k", "-Shift", "-Control"]
        );
        let Stroke::Down(key) = &control[2] else {
            panic!()
        };
        assert_eq!(key.text, None);
    }

    #[test]
    fn text_and_keys_mix() {
        assert_eq!(
            keys(&strokes("hi{enter}")),
            ["+h", "-h", "+i", "-i", "+Enter", "-Enter"]
        );
    }

    #[test]
    fn braces_around_unknown_names_are_typed() {
        assert_eq!(keys(&strokes("{taylor}")).len(), 16);
        assert_eq!(keys(&typing("{enter}")).len(), 14);
    }

    #[test]
    fn characters_have_us_keyboard_codes() {
        assert_eq!(Key::character('a').code, "KeyA");
        assert_eq!(Key::character('a').key_code, 65);
        assert_eq!(Key::character('7').code, "Digit7");
        assert_eq!(Key::character('?').code, "Slash");
        assert_eq!(Key::character('\n').key, "Enter");
        assert_eq!(Key::character('é').text.as_deref(), Some("é"));
    }
}
