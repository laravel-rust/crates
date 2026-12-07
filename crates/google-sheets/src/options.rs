//! The options of the values API, as Google names them.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// An option name that isn't one of Google's.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{given}` isn't one of {expected}")]
pub struct UnknownOption {
    given: String,
    expected: &'static str,
}

macro_rules! options {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$variant_meta:meta])* $variant:ident => $text:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[non_exhaustive]
        pub enum $name {
            $(
                $(#[$variant_meta])*
                #[serde(rename = $text)]
                $variant,
            )+
        }

        impl $name {
            /// The name Google gives the option.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $text, )+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = UnknownOption;

            /// Read Google's name for the option, in any letter case.
            fn from_str(given: &str) -> Result<Self, Self::Err> {
                let normalized = given.trim().to_ascii_uppercase().replace(['-', ' '], "_");
                match normalized.as_str() {
                    $( $text => Ok(Self::$variant), )+
                    _ => Err(UnknownOption {
                        given: given.to_owned(),
                        expected: concat!($( $text, " " ),+),
                    }),
                }
            }
        }
    };
}

options! {
    /// Whether the values are rows or columns: Google's `majorDimension`.
    ///
    /// With `A1=1, B1=2, A2=3, B2=4`, reading `A1:B2` by [`Rows`](Self::Rows) gives
    /// `[[1, 2], [3, 4]]`, and by [`Columns`](Self::Columns) gives `[[1, 3], [2, 4]]`.
    MajorDimension {
        /// `DIMENSION_UNSPECIFIED`: Google's default, which is rows.
        #[default]
        Unspecified => "DIMENSION_UNSPECIFIED",
        /// `ROWS`: each inner list is a row.
        Rows => "ROWS",
        /// `COLUMNS`: each inner list is a column.
        Columns => "COLUMNS",
    }
}

options! {
    /// How values are written in what Google answers: Google's `valueRenderOption`.
    ValueRenderOption {
        /// `FORMATTED_VALUE`: as the cell shows it, such as `"$1.23"`. Google's default. Every
        /// value is then a string.
        #[default]
        FormattedValue => "FORMATTED_VALUE",
        /// `UNFORMATTED_VALUE`: calculated, but not formatted, so numbers are numbers and
        /// booleans are booleans.
        UnformattedValue => "UNFORMATTED_VALUE",
        /// `FORMULA`: formulas as they were written, such as `"=A1"`, and other values
        /// unformatted.
        Formula => "FORMULA",
    }
}

options! {
    /// How dates and times are written in what Google answers, when values aren't formatted:
    /// Google's `dateTimeRenderOption`.
    DateTimeRenderOption {
        /// `SERIAL_NUMBER`: a number of days since 30 December 1899, with the time as a fraction.
        /// Google's default.
        #[default]
        SerialNumber => "SERIAL_NUMBER",
        /// `FORMATTED_STRING`: as the cell's number format writes it.
        FormattedString => "FORMATTED_STRING",
    }
}

options! {
    /// How written values are read: Google's `valueInputOption`.
    ValueInputOption {
        /// `RAW`: stored as they are. A string that looks like a number stays a string. The
        /// default here, as in the PHP package.
        #[default]
        Raw => "RAW",
        /// `USER_ENTERED`: read as if someone typed them in Google Sheets, so `"3"` becomes a
        /// number, `"2024-01-31"` a date and `"=A1*2"` a formula.
        UserEntered => "USER_ENTERED",
    }
}

options! {
    /// Where appended rows go: Google's `insertDataOption`.
    InsertDataOption {
        /// `OVERWRITE`: into the rows after the table, writing over what they hold. The default,
        /// as in the PHP package.
        #[default]
        Overwrite => "OVERWRITE",
        /// `INSERT_ROWS`: into new rows inserted after the table, moving what is below it down.
        InsertRows => "INSERT_ROWS",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_written_as_google_names_them() {
        assert_eq!(MajorDimension::Columns.as_str(), "COLUMNS");
        assert_eq!(
            ValueRenderOption::UnformattedValue.to_string(),
            "UNFORMATTED_VALUE"
        );
        assert_eq!(
            DateTimeRenderOption::FormattedString.as_str(),
            "FORMATTED_STRING"
        );
        assert_eq!(ValueInputOption::default(), ValueInputOption::Raw);
        assert_eq!(InsertDataOption::default().as_str(), "OVERWRITE");
        assert_eq!(
            serde_json::to_string(&MajorDimension::Rows).unwrap(),
            "\"ROWS\""
        );
    }

    #[test]
    fn options_are_read_in_any_letter_case() {
        assert_eq!(
            "user_entered".parse::<ValueInputOption>(),
            Ok(ValueInputOption::UserEntered)
        );
        assert_eq!(
            "insert-rows".parse::<InsertDataOption>(),
            Ok(InsertDataOption::InsertRows)
        );
        assert_eq!(
            "DIMENSION_UNSPECIFIED".parse::<MajorDimension>(),
            Ok(MajorDimension::Unspecified)
        );

        let error = "SIDEWAYS".parse::<MajorDimension>().unwrap_err();
        assert!(error.to_string().contains("ROWS"), "{error}");
    }
}
