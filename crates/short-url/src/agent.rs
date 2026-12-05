//! What a visitor's `User-Agent` header says about their browser and device.

use woothee::parser::Parser;

/// The kind of device a visit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceType {
    /// A desktop or laptop computer.
    Desktop,
    /// A phone.
    Mobile,
    /// A tablet.
    Tablet,
    /// A crawler or another program.
    Robot,
}

impl DeviceType {
    /// The text stored in a visit's `device_type` column.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
            Self::Tablet => "tablet",
            Self::Robot => "robot",
        }
    }
}

/// What could be told from a `User-Agent` header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Agent {
    pub(crate) browser: Option<String>,
    pub(crate) browser_version: Option<String>,
    pub(crate) operating_system: Option<String>,
    pub(crate) operating_system_version: Option<String>,
    pub(crate) device_type: Option<DeviceType>,
}

/// The word the parser uses for something it couldn't tell.
const UNKNOWN: &str = "UNKNOWN";

pub(crate) fn parse(user_agent: Option<&str>) -> Agent {
    let Some(user_agent) = user_agent.filter(|agent| !agent.trim().is_empty()) else {
        return Agent::default();
    };
    let Some(result) = Parser::new().parse(user_agent) else {
        return Agent::default();
    };

    let known = |value: &str| (!value.is_empty() && value != UNKNOWN).then(|| value.to_owned());

    let device_type = match result.category {
        "pc" => Some(DeviceType::Desktop),
        "smartphone" if is_tablet(result.os, user_agent) => Some(DeviceType::Tablet),
        "smartphone" | "mobilephone" => Some(DeviceType::Mobile),
        "crawler" => Some(DeviceType::Robot),
        _ => None,
    };

    Agent {
        browser: known(result.name),
        browser_version: known(result.version),
        operating_system: known(result.os),
        operating_system_version: known(&result.os_version),
        device_type,
    }
}

/// An iPad says so. An Android tablet is an Android device whose browser doesn't call
/// itself mobile.
fn is_tablet(os: &str, user_agent: &str) -> bool {
    os == "iPad" || (os == "Android" && !user_agent.contains("Mobile"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const SAFARI_MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Safari/605.1.15";
    const FIREFOX_LINUX: &str =
        "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
    const SAFARI_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1";
    const SAFARI_IPAD: &str = "Mozilla/5.0 (iPad; CPU OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1";
    const CHROME_ANDROID_PHONE: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
    const CHROME_ANDROID_TABLET: &str = "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const GOOGLEBOT: &str =
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";

    const EDGE_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

    fn agent(
        browser: &str,
        browser_version: &str,
        operating_system: &str,
        operating_system_version: Option<&str>,
        device_type: DeviceType,
    ) -> Agent {
        Agent {
            browser: Some(browser.to_owned()),
            browser_version: Some(browser_version.to_owned()),
            operating_system: Some(operating_system.to_owned()),
            operating_system_version: operating_system_version.map(str::to_owned),
            device_type: Some(device_type),
        }
    }

    #[test]
    fn desktop_browsers_are_recognized() {
        assert_eq!(
            parse(Some(CHROME_WINDOWS)),
            agent(
                "Chrome",
                "131.0.0.0",
                "Windows 10",
                Some("NT 10.0"),
                DeviceType::Desktop
            )
        );
        assert_eq!(
            parse(Some(SAFARI_MAC)),
            agent(
                "Safari",
                "17.6",
                "Mac OSX",
                Some("10.15.7"),
                DeviceType::Desktop
            )
        );
        assert_eq!(
            parse(Some(FIREFOX_LINUX)),
            agent("Firefox", "133.0", "Linux", None, DeviceType::Desktop)
        );

        let edge = parse(Some(EDGE_WINDOWS));
        assert_eq!(edge.browser.as_deref(), Some("Edge"));
        assert_eq!(edge.device_type, Some(DeviceType::Desktop));
    }

    #[test]
    fn phones_and_tablets_are_told_apart() {
        assert_eq!(
            parse(Some(SAFARI_IPHONE)),
            agent("Safari", "17.6", "iPhone", Some("17.6"), DeviceType::Mobile)
        );
        assert_eq!(
            parse(Some(SAFARI_IPAD)),
            agent("Safari", "17.6", "iPad", Some("17.6"), DeviceType::Tablet)
        );
        assert_eq!(
            parse(Some(CHROME_ANDROID_PHONE)),
            agent(
                "Chrome",
                "131.0.0.0",
                "Android",
                Some("14"),
                DeviceType::Mobile
            )
        );
        assert_eq!(
            parse(Some(CHROME_ANDROID_TABLET)),
            agent(
                "Chrome",
                "131.0.0.0",
                "Android",
                Some("14"),
                DeviceType::Tablet
            )
        );
    }

    #[test]
    fn crawlers_are_robots_and_other_programs_have_no_device() {
        let googlebot = parse(Some(GOOGLEBOT));
        assert_eq!(googlebot.browser.as_deref(), Some("Googlebot"));
        assert_eq!(googlebot.device_type, Some(DeviceType::Robot));
        assert_eq!(googlebot.operating_system, None);

        assert_eq!(parse(Some("curl/8.5.0")).device_type, None);
        assert_eq!(
            parse(Some("something nobody has heard of")),
            Agent::default()
        );
    }

    #[test]
    fn no_agent_tells_nothing() {
        assert_eq!(parse(None), Agent::default());
        assert_eq!(parse(Some("")), Agent::default());
        assert_eq!(parse(Some("   ")), Agent::default());
    }
}
