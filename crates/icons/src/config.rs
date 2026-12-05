use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use laravel::config::{Config, Env};
use laravel::embed::Embedded;

use crate::Error;
use crate::svg::{Contents, Svg};

/// Where an application keeps its own icons, unless `ICONS_PATH` says otherwise.
const DEFAULT_PATH: &str = "resources/svg";

/// The prefix of an application's own icons, unless `ICONS_PREFIX` says otherwise.
const DEFAULT_PREFIX: &str = "icon";

/// The name of the set that holds an application's own icons.
pub const DEFAULT_SET: &str = "default";

/// The icon sets an application can draw from, and what every icon gets by default.
///
/// The provider fills this in from the environment. Change it in your application's
/// `with_config`:
///
/// ```no_run
/// use laravel::Application;
/// use laravel_icons::{IconSet, IconsConfig, IconsServiceProvider};
///
/// let app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(IconsServiceProvider);
///     })
///     .with_config(|config, _| {
///         let icons = config.section_mut::<IconsConfig>();
///
///         icons.class = "icon".into();
///         icons.add(IconSet::directory("brands", "brand", "resources/brands"));
///     });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Default)]
pub struct IconsConfig {
    /// Classes every icon gets, before its set's classes and the ones you pass.
    pub class: String,

    /// Attributes every icon gets. A set's attributes and the ones you pass override them.
    pub attributes: BTreeMap<String, String>,

    /// The icon to render when one can't be found and its set has no fallback of its own. A
    /// full name with its prefix, such as `heroicon-o-question-mark-circle`.
    pub fallback: Option<String>,

    sets: Vec<IconSet>,
}

impl IconsConfig {
    /// The icons configuration of an application that is being configured, created on first
    /// use. A package that brings an icon set calls this from its provider's `config` method,
    /// so that it doesn't matter which provider runs first:
    ///
    /// ```
    /// use laravel::config::{Config, Env};
    /// use laravel_icons::{IconSet, IconsConfig};
    ///
    /// fn config(config: &mut Config, _env: &Env) {
    ///     IconsConfig::of(config).add(IconSet::directory("brands", "brand", "resources/brands"));
    /// }
    /// ```
    pub fn of(config: &mut Config) -> &mut Self {
        if config.get::<Self>().is_none() {
            config.set(Self::default());
        }

        config.section_mut::<Self>()
    }

    /// Add an icon set. A set that has the same name is replaced, which is how you change a
    /// set a package registered.
    pub fn add(&mut self, set: IconSet) -> &mut Self {
        match self
            .sets
            .iter_mut()
            .find(|existing| existing.name == set.name)
        {
            Some(existing) => *existing = set,
            None => self.sets.push(set),
        }

        self
    }

    /// Take an icon set out, and return it if it was there.
    pub fn remove(&mut self, name: &str) -> Option<IconSet> {
        let index = self.sets.iter().position(|set| set.name == name)?;

        Some(self.sets.remove(index))
    }

    /// The icon set with this name.
    #[must_use]
    pub fn set(&self, name: &str) -> Option<&IconSet> {
        self.sets.iter().find(|set| set.name == name)
    }

    /// Every icon set, in the order they were added.
    #[must_use]
    pub fn sets(&self) -> &[IconSet] {
        &self.sets
    }

    /// Read `ICONS_CLASS`, `ICONS_FALLBACK`, `ICONS_PATH` and `ICONS_PREFIX`.
    ///
    /// The application's own icons become the `default` set when `ICONS_PATH` is set, or when
    /// the `resources/svg` folder exists.
    pub(crate) fn load_env(&mut self, env: &Env, base_path: &Path) {
        if let Some(class) = env.get::<String>("ICONS_CLASS") {
            self.class = class;
        }

        if let Some(fallback) = env.get::<String>("ICONS_FALLBACK") {
            self.fallback = Some(fallback).filter(|fallback| !fallback.is_empty());
        }

        let path = env
            .get::<String>("ICONS_PATH")
            .filter(|path| !path.is_empty());
        let prefix = env
            .get::<String>("ICONS_PREFIX")
            .filter(|prefix| !prefix.is_empty())
            .unwrap_or_else(|| DEFAULT_PREFIX.to_owned());

        match path {
            Some(path) => {
                self.add(IconSet::directory(DEFAULT_SET, prefix, path));
            }
            None if base_path.join(DEFAULT_PATH).is_dir() => {
                self.add(IconSet::directory(DEFAULT_SET, prefix, DEFAULT_PATH));
            }
            None => {}
        }
    }

    /// Check what can be checked before the first icon is asked for: that every folder is
    /// there, and that every set can be reached by its prefix.
    pub(crate) fn validate(&self, base_path: &Path) -> Result<(), Error> {
        for (index, set) in self.sets.iter().enumerate() {
            let usable = !set.prefix.is_empty()
                && !set.prefix.starts_with('-')
                && !set.prefix.ends_with('-')
                && set
                    .prefix
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-');

            if !usable {
                return Err(Error::InvalidPrefix {
                    set: set.name.clone(),
                    prefix: set.prefix.clone(),
                });
            }

            if let Some(earlier) = self.sets[..index]
                .iter()
                .find(|earlier| earlier.prefix == set.prefix)
            {
                return Err(Error::DuplicatePrefix {
                    prefix: set.prefix.clone(),
                    first: earlier.name.clone(),
                    second: set.name.clone(),
                });
            }

            if let Source::Directory { path, .. } = &set.source
                && !base_path.join(path).is_dir()
            {
                return Err(Error::MissingFolder {
                    set: set.name.clone(),
                    path: path.display().to_string(),
                });
            }
        }

        Ok(())
    }

    /// Find an icon by its full name, falling back as the configuration says.
    pub(crate) fn find(&self, name: &str, base_path: &Path, debug: bool) -> Result<Svg, Error> {
        if !is_icon_name(name) {
            return Err(Error::InvalidName(name.to_owned()));
        }

        let missing = match self.look_up(name, base_path, debug) {
            Ok(svg) => return Ok(svg),
            Err(missing) => missing,
        };

        // The set's own fallback first, then the one for every set.
        let set_fallback = self.set_for(name).and_then(|(set, _)| {
            let fallback = set.fallback.as_deref()?;

            Some(format!("{}-{fallback}", set.prefix))
        });

        for fallback in [set_fallback.as_deref(), self.fallback.as_deref()]
            .into_iter()
            .flatten()
        {
            if fallback != name
                && let Ok(svg) = self.look_up(fallback, base_path, debug)
            {
                return Ok(svg);
            }
        }

        Err(missing)
    }

    /// The set a name belongs to, and the icon's name within that set. When one prefix starts
    /// with another, as `heroicon` and `heroicon-brand` do, the longer one wins. A name that
    /// starts with no set's prefix is looked for in the application's own icons, so `camera`
    /// finds the same icon as `icon-camera`.
    fn set_for<'a>(&self, name: &'a str) -> Option<(&IconSet, &'a str)> {
        self.sets
            .iter()
            .filter_map(|set| {
                let icon = name.strip_prefix(set.prefix.as_str())?.strip_prefix('-')?;

                Some((set, icon))
            })
            .max_by_key(|(set, _)| set.prefix.len())
            .or_else(|| Some((self.set(DEFAULT_SET)?, name)))
    }

    fn look_up(&self, name: &str, base_path: &Path, debug: bool) -> Result<Svg, Error> {
        let Some((set, icon)) = self.set_for(name) else {
            let mut prefixes: Vec<String> = self
                .sets
                .iter()
                .map(|set| format!("`{}-`", set.prefix))
                .collect();
            prefixes.sort();

            return Err(if prefixes.is_empty() {
                Error::NoSets
            } else {
                Error::UnknownSet {
                    name: name.to_owned(),
                    prefixes: prefixes.join(", "),
                }
            });
        };

        let Some(contents) = set.read(icon, base_path, debug) else {
            return Err(Error::NotFound {
                name: name.to_owned(),
                set: set.name.clone(),
            });
        };

        let class = [self.class.trim(), set.class.trim()]
            .into_iter()
            .filter(|class| !class.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let attributes = self
            .attributes
            .iter()
            .chain(&set.attributes)
            .map(|(name, value)| (name.clone(), value.clone()));

        let svg = Svg::new(name.to_owned(), contents, class, attributes);

        if svg.is_svg() {
            Ok(svg)
        } else {
            Err(Error::NotSvg(name.to_owned()))
        }
    }
}

/// A named collection of icons that share a prefix.
///
/// An icon is asked for as `<prefix>-<name>`, so the icon `camera` of a set with the prefix
/// `icon` is `icon-camera`. An icon in a subfolder is named with dots: `icon-solid.camera`.
/// The icons of the set named `default`, which are your application's own, can also be asked
/// for without the prefix.
#[derive(Debug, Clone)]
#[must_use]
pub struct IconSet {
    name: String,
    prefix: String,
    source: Source,
    class: String,
    attributes: BTreeMap<String, String>,
    fallback: Option<String>,
}

/// Where a set's files are.
#[derive(Debug, Clone)]
enum Source {
    Directory {
        path: PathBuf,
        /// The icons that have been read, kept while the application isn't in debug mode.
        read: Arc<RwLock<HashMap<String, Arc<str>>>>,
    },
    Embedded(Embedded),
}

impl IconSet {
    /// A set whose `.svg` files are in a folder, read when they are first used. A relative
    /// path starts at the application's base path, like `resources/svg`.
    ///
    /// The folder ships with your application, next to `resources/views`.
    pub fn directory(
        name: impl Into<String>,
        prefix: impl Into<String>,
        path: impl Into<PathBuf>,
    ) -> Self {
        Self::new(
            name,
            prefix,
            Source::Directory {
                path: path.into(),
                read: Arc::default(),
            },
        )
    }

    /// A set whose `.svg` files are compiled into the binary with
    /// [`laravel::embed!`](laravel::embed!), which is how a package ships its icons:
    ///
    /// ```ignore
    /// IconSet::embedded("heroicons", "heroicon", laravel::embed!("resources/svg"))
    /// ```
    pub fn embedded(name: impl Into<String>, prefix: impl Into<String>, files: Embedded) -> Self {
        Self::new(name, prefix, Source::Embedded(files))
    }

    fn new(name: impl Into<String>, prefix: impl Into<String>, source: Source) -> Self {
        Self {
            name: name.into(),
            prefix: prefix.into(),
            source,
            class: String::new(),
            attributes: BTreeMap::new(),
            fallback: None,
        }
    }

    /// Give every icon in the set these classes, after the ones every icon gets.
    pub fn class(mut self, class: impl Into<String>) -> Self {
        self.class = class.into();
        self
    }

    /// Give every icon in the set this attribute. It overrides an attribute every icon gets
    /// and one the icon's file has.
    pub fn attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.insert(name.into(), value.into());
        self
    }

    /// Render this icon of the set when one that was asked for isn't in it. The name is given
    /// without the prefix.
    pub fn fallback(mut self, icon: impl Into<String>) -> Self {
        self.fallback = Some(icon.into());
        self
    }

    /// Change the prefix the set's icons are asked for by.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// The set's name, which identifies it in the configuration.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The text of an icon's file. A dot in the name is a folder: `solid.camera` is
    /// `solid/camera.svg`.
    fn read(&self, icon: &str, base_path: &Path, debug: bool) -> Option<Contents> {
        let file = format!("{}.svg", icon.replace('.', "/"));

        match &self.source {
            Source::Embedded(files) => {
                let contents = std::str::from_utf8(files.get(&file)?).ok()?;

                Some(Contents::Static(contents))
            }
            Source::Directory { path, read } => {
                // In debug mode every use reads the file, so an edited icon shows at once.
                if !debug
                    && let Some(contents) = read
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(icon)
                {
                    return Some(Contents::Shared(Arc::clone(contents)));
                }

                let contents: Arc<str> = std::fs::read_to_string(base_path.join(path).join(file))
                    .ok()?
                    .into();

                if !debug {
                    read.write()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(icon.to_owned(), Arc::clone(&contents));
                }

                Some(Contents::Shared(contents))
            }
        }
    }
}

/// Whether a name can be an icon's name: letters, digits, dashes and underscores, with single
/// dots between the parts. A name is turned into a file path, so nothing else is let through.
fn is_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_names_cant_leave_their_folder() {
        for name in [
            "camera",
            "icon-camera",
            "solid.camera",
            "o-arrow-left",
            "Logo_2",
        ] {
            assert!(is_icon_name(name), "{name}");
        }

        for name in [
            "",
            ".",
            "..",
            "../secret",
            "icon-../../.env",
            "a/b",
            "a\\b",
            "a..b",
            ".hidden",
            "trailing.",
            "with space",
            "ic\u{f4}ne",
            "a\0b",
        ] {
            assert!(!is_icon_name(name), "{name:?}");
        }
    }

    #[test]
    fn a_set_added_twice_is_replaced() {
        let mut icons = IconsConfig::default();

        icons
            .add(IconSet::directory("brands", "brand", "resources/brands"))
            .add(IconSet::directory("flags", "flag", "resources/flags"))
            .add(IconSet::directory("brands", "logo", "resources/logos").class("logo"));

        let names: Vec<&str> = icons.sets().iter().map(IconSet::name).collect();
        assert_eq!(names, ["brands", "flags"]);
        assert_eq!(icons.set("brands").unwrap().prefix, "logo");

        assert_eq!(icons.remove("flags").unwrap().name(), "flags");
        assert!(icons.remove("flags").is_none());
        assert!(icons.set("flags").is_none());
    }

    #[test]
    fn the_longest_matching_prefix_wins() {
        let mut icons = IconsConfig::default();
        icons
            .add(IconSet::directory("heroicons", "heroicon", "a"))
            .add(IconSet::directory("brands", "heroicon-brand", "b"));

        let (set, icon) = icons.set_for("heroicon-o-arrow-left").unwrap();
        assert_eq!((set.name(), icon), ("heroicons", "o-arrow-left"));

        let (set, icon) = icons.set_for("heroicon-brand-github").unwrap();
        assert_eq!((set.name(), icon), ("brands", "github"));

        assert!(icons.set_for("heroicon").is_none());
        assert!(icons.set_for("heroicons-x").is_none());
        assert!(icons.set_for("camera").is_none());

        // With a set of the application's own icons, a name without a prefix is one of them.
        icons.add(IconSet::directory(DEFAULT_SET, "icon", "c"));

        let (set, icon) = icons.set_for("icon-camera").unwrap();
        assert_eq!((set.name(), icon), (DEFAULT_SET, "camera"));

        let (set, icon) = icons.set_for("camera").unwrap();
        assert_eq!((set.name(), icon), (DEFAULT_SET, "camera"));

        let (set, icon) = icons.set_for("arrow-left").unwrap();
        assert_eq!((set.name(), icon), (DEFAULT_SET, "arrow-left"));

        let (set, icon) = icons.set_for("heroicon-o-arrow-left").unwrap();
        assert_eq!((set.name(), icon), ("heroicons", "o-arrow-left"));
    }

    #[test]
    fn prefixes_are_checked() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"));

        let mut icons = IconsConfig::default();
        icons.add(IconSet::directory("a", "", "src"));
        assert!(matches!(
            icons.validate(base),
            Err(Error::InvalidPrefix { .. })
        ));

        let mut icons = IconsConfig::default();
        icons.add(IconSet::directory("a", "my icons", "src"));
        assert!(matches!(
            icons.validate(base),
            Err(Error::InvalidPrefix { .. })
        ));

        let mut icons = IconsConfig::default();
        icons.add(IconSet::directory("a", "icon-", "src"));
        assert!(matches!(
            icons.validate(base),
            Err(Error::InvalidPrefix { .. })
        ));

        let mut icons = IconsConfig::default();
        icons
            .add(IconSet::directory("a", "icon", "src"))
            .add(IconSet::directory("b", "icon", "tests"));
        assert_eq!(
            icons.validate(base).unwrap_err().to_string(),
            "The icon sets `a` and `b` both use the prefix `icon`."
        );

        let mut icons = IconsConfig::default();
        icons.add(IconSet::directory("a", "icon", "not/here"));
        assert_eq!(
            icons.validate(base).unwrap_err().to_string(),
            "The `a` icon set reads from `not/here`, which isn't a folder."
        );

        let mut icons = IconsConfig::default();
        icons
            .add(IconSet::directory("a", "icon", "src"))
            .add(IconSet::directory("b", "icon-2", "tests"));
        assert!(icons.validate(base).is_ok());
    }
}
