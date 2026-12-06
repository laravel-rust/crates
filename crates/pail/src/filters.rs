use crate::Error;
use crate::record::Record;

/// Which messages a `pail` command shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// Text that has to be somewhere in the message, its fields or where it came from.
    filter: Option<String>,
    /// Text that has to be in the message itself.
    message: Option<String>,
    /// The one level to show, as `tracing` writes it.
    level: Option<&'static str>,
    /// The ID of the signed-in user.
    user: Option<String>,
}

impl Filters {
    pub(crate) fn new(
        filter: Option<String>,
        message: Option<String>,
        level: Option<&str>,
        user: Option<String>,
    ) -> Result<Self, Error> {
        Ok(Self {
            filter: filter.map(|text| text.to_lowercase()),
            message: message.map(|text| text.to_lowercase()),
            level: level.map(parse_level).transpose()?,
            user,
        })
    }

    pub(crate) fn accepts(&self, record: &Record) -> bool {
        if let Some(user) = &self.user
            && record.user().as_ref() != Some(user)
        {
            return false;
        }

        if let Some(level) = self.level
            && !record.level.eq_ignore_ascii_case(level)
        {
            return false;
        }

        if let Some(filter) = &self.filter
            && !record.searchable().to_lowercase().contains(filter)
        {
            return false;
        }

        if let Some(message) = &self.message
            && !record.message.to_lowercase().contains(message)
        {
            return false;
        }

        true
    }
}

/// A level as someone might type it, as `tracing` writes it.
fn parse_level(level: &str) -> Result<&'static str, Error> {
    match level.trim().to_ascii_lowercase().as_str() {
        "error" => Ok("ERROR"),
        "warn" | "warning" => Ok("WARN"),
        "info" => Ok("INFO"),
        "debug" => Ok("DEBUG"),
        "trace" => Ok("TRACE"),
        _ => Err(Error::UnknownLevel(level.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::tests::request_record;

    fn filters(
        filter: Option<&str>,
        message: Option<&str>,
        level: Option<&str>,
        user: Option<&str>,
    ) -> Filters {
        Filters::new(
            filter.map(str::to_owned),
            message.map(str::to_owned),
            level,
            user.map(str::to_owned),
        )
        .unwrap()
    }

    #[test]
    fn without_filters_everything_is_shown() {
        assert!(Filters::default().accepts(&request_record()));
        assert!(Filters::default().accepts(&Record::default()));
    }

    #[test]
    fn filter_looks_everywhere_and_ignores_case() {
        let record = request_record();

        for text in [
            "payment",
            "CARD DECLINED",
            "app::billing",
            "/checkout",
            "acme",
            "error",
            "order.id=42",
        ] {
            assert!(
                filters(Some(text), None, None, None).accepts(&record),
                "{text}"
            );
        }

        assert!(!filters(Some("refund"), None, None, None).accepts(&record));
    }

    #[test]
    fn message_looks_only_at_the_message() {
        let record = request_record();

        assert!(filters(None, Some("payment failed"), None, None).accepts(&record));
        assert!(filters(None, Some("FAILED"), None, None).accepts(&record));
        // In a field, not in the message.
        assert!(!filters(None, Some("card declined"), None, None).accepts(&record));
        assert!(!filters(None, Some("checkout"), None, None).accepts(&record));
    }

    #[test]
    fn level_shows_one_level() {
        let record = request_record();

        for level in ["error", "ERROR", " Error "] {
            assert!(
                filters(None, None, Some(level), None).accepts(&record),
                "{level}"
            );
        }
        for level in ["warn", "warning", "info", "debug", "trace"] {
            assert!(
                !filters(None, None, Some(level), None).accepts(&record),
                "{level}"
            );
        }

        let warning = Record {
            level: "WARN".to_owned(),
            ..Record::default()
        };
        assert!(filters(None, None, Some("warning"), None).accepts(&warning));
        assert!(filters(None, None, Some("warn"), None).accepts(&warning));

        assert_eq!(
            Filters::new(None, None, Some("loud"), None),
            Err(Error::UnknownLevel("loud".to_owned()))
        );
    }

    #[test]
    fn user_matches_the_whole_id() {
        let record = request_record();

        assert!(filters(None, None, None, Some("7")).accepts(&record));
        assert!(!filters(None, None, None, Some("70")).accepts(&record));
        assert!(!filters(None, None, None, Some("1")).accepts(&record));

        // A message nobody was signed in for isn't anybody's.
        assert!(!filters(None, None, None, Some("7")).accepts(&Record::default()));
    }

    #[test]
    fn every_filter_has_to_match() {
        let record = request_record();

        assert!(
            filters(Some("checkout"), Some("payment"), Some("error"), Some("7")).accepts(&record)
        );
        assert!(
            !filters(Some("checkout"), Some("payment"), Some("info"), Some("7")).accepts(&record)
        );
        assert!(
            !filters(Some("checkout"), Some("refund"), Some("error"), Some("7")).accepts(&record)
        );
    }
}
