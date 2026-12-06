//! Sizes and colors that are printed into CSS.

/// The height or the width of a chart: a number of pixels, or any CSS size.
///
/// ```
/// use laravel_charts::Size;
///
/// assert_eq!(Size::from(300).to_string(), "300px");
/// assert_eq!(Size::from("50vh").to_string(), "50vh");
/// assert_eq!(Size::from("calc(100% - 2rem)").to_string(), "calc(100% - 2rem)");
/// ```
///
/// A size may come from anywhere. Only letters, digits, spaces and `. % + - * / ( ) ,` are
/// kept, so it can't leave the style it is printed in:
///
/// ```
/// use laravel_charts::Size;
///
/// assert_eq!(Size::from("10px;background:url(//evil)").to_string(), "10pxbackgroundurl(//evil)");
/// assert_eq!(Size::from("\"><script>").to_string(), "script");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Size(String);

impl Size {
    /// The size as CSS, or `None` when there is nothing left to print, as for `0` and `""`.
    pub(crate) fn css(&self) -> Option<&str> {
        (!self.0.is_empty()).then_some(self.0.as_str())
    }
}

impl From<u32> for Size {
    fn from(pixels: u32) -> Self {
        if pixels == 0 {
            Self(String::new())
        } else {
            Self(format!("{pixels}px"))
        }
    }
}

impl From<&str> for Size {
    fn from(css: &str) -> Self {
        Self(clean(css, " .%+-*/(),"))
    }
}

impl From<String> for Size {
    fn from(css: String) -> Self {
        Self::from(css.as_str())
    }
}

impl std::fmt::Display for Size {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A CSS color with everything removed that a color has no use for.
pub(crate) fn color(color: &str) -> String {
    clean(color, " .%+-/(),#")
}

fn clean(text: &str, allowed: &str) -> String {
    text.trim()
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || allowed.contains(*character))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_and_nothing_print_no_size() {
        assert_eq!(Size::from(0).css(), None);
        assert_eq!(Size::from("").css(), None);
        assert_eq!(Size::from("  ;{}\\  ").css(), None);
        assert_eq!(Size::from(400).css(), Some("400px"));
        assert_eq!(Size::from(String::from(" 100% ")).css(), Some("100%"));
    }

    #[test]
    fn colors_keep_what_colors_are_written_with() {
        assert_eq!(color("#22292F"), "#22292F");
        assert_eq!(color("rgb(0 0 0 / 50%)"), "rgb(0 0 0 / 50%)");
        assert_eq!(color("hsl(210, 40%, 50%)"), "hsl(210, 40%, 50%)");
        assert_eq!(color("var(--brand)"), "var(--brand)");
        assert_eq!(
            color("red\"><script>alert(1)</script>"),
            "redscriptalert(1)/script"
        );
        assert_eq!(color("red;} body{display:none"), "red bodydisplaynone");
    }
}
