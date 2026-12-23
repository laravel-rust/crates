//! Translations: the modules' language files and the application's own, looked up by key.
//!
//! A key names a JSON file and an entry in it. `blog::messages.welcome` is the `welcome` entry of
//! `lang/en/messages.json` in the module whose alias is `blog`, and `messages.welcome` is the same
//! entry in the application's own `lang/en/messages.json`. Entries may nest, so
//! `blog::messages.nav.home` reads `{"nav": {"home": ".."}}`.
//!
//! ```no_run
//! use laravel_app_modules::lang;
//!
//! # fn example() {
//! let greeting = lang::trans_with("blog::messages.welcome", [("name", "Taylor")]);
//! let count = lang::trans_choice("blog::messages.posts", 3, [("author", "Taylor")]);
//! # }
//! ```
//!
//! A translation that's missing in the current locale comes from the fallback locale, and a key
//! that's missing in both comes back as it is.
//!
//! Laravel's own translations, which are keyed by their English text (`laravel::lang::get!`), stay
//! as they are beside these. A text that no file here translates, such as `Welcome back`, is
//! passed on to them, so [`trans`] and the `__` function of views find both kinds. The locale is Laravel's: [`locale`] and [`set_locale`] read and set the one that
//! `laravel::lang::locale` and `laravel::lang::set_locale` do.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use laravel::context::{self, Context};
use laravel::embed::Embedded;
use serde_json::Value;

use crate::ModulesConfig;

/// The context key that version 0.3 kept the locale of a request or job under, before Laravel had
/// a locale of its own. A job that it queued still carries it.
const LOCALE_KEY: &str = "laravel_app_modules.locale";

/// Where a module's translations are: files embedded in the binary, or a directory.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum LangSource {
    /// Files embedded with `laravel::embed!("lang")`.
    Embedded(Embedded),
    /// A directory. A relative directory is relative to the application's directory.
    Directory(PathBuf),
}

impl From<Embedded> for LangSource {
    fn from(files: Embedded) -> Self {
        Self::Embedded(files)
    }
}

impl From<PathBuf> for LangSource {
    fn from(directory: PathBuf) -> Self {
        Self::Directory(directory)
    }
}

impl From<&str> for LangSource {
    fn from(directory: &str) -> Self {
        Self::Directory(directory.into())
    }
}

impl From<String> for LangSource {
    fn from(directory: String) -> Self {
        Self::Directory(directory.into())
    }
}

/// Looks up translations in the enabled modules' language files and in the application's `lang`
/// directory.
///
/// The provider builds one and keeps it in the configuration, and the functions of this module use
/// it. A test may build its own:
///
/// ```
/// use laravel_app_modules::lang::Translator;
///
/// let directory = std::env::temp_dir().join("translator-doc/lang");
/// std::fs::create_dir_all(directory.join("en")).unwrap();
/// std::fs::write(directory.join("en/messages.json"), r#"{"hello": "Hello, :name!"}"#).unwrap();
///
/// let translator = Translator::new(&directory);
///
/// assert_eq!(translator.get("messages.hello", "en", &[("name", "Taylor")]), "Hello, Taylor!");
/// assert_eq!(translator.get("messages.missing", "en", &[]), "messages.missing");
/// ```
pub struct Translator {
    namespaces: BTreeMap<String, LangSource>,
    directory: PathBuf,
    cache_directories: bool,
    cache: RwLock<HashMap<String, Option<Arc<Value>>>>,
}

impl Translator {
    /// A translator for the application whose language files are in `directory`.
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            namespaces: BTreeMap::new(),
            directory: directory.into(),
            cache_directories: true,
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// Add the translations of a namespace, such as a module's alias.
    #[must_use]
    pub fn namespace(
        mut self,
        namespace: impl Into<String>,
        source: impl Into<LangSource>,
    ) -> Self {
        let source = match source.into() {
            LangSource::Directory(directory) if directory.is_relative() => LangSource::Directory(
                self.directory
                    .parent()
                    .unwrap_or_else(|| Path::new(""))
                    .join(directory),
            ),
            source => source,
        };
        self.namespaces.insert(namespace.into(), source);
        self
    }

    /// Read files from directories again on every lookup, instead of once. The provider does this
    /// while `APP_DEBUG` is on, so edits show without a restart.
    #[must_use]
    pub const fn reload_directories(mut self, reload: bool) -> Self {
        self.cache_directories = !reload;
        self
    }

    /// Whether the key has a translation in the locale.
    #[must_use]
    pub fn has(&self, key: &str, locale: &str) -> bool {
        self.find(key, locale).is_some()
    }

    /// The translation of `key` in `locale`, or in `fallback` when `locale` has none, with its
    /// placeholders replaced. A key without a translation comes back as it is.
    #[must_use]
    pub fn get(&self, key: &str, locale: &str, replace: &[(&str, &str)]) -> String {
        self.get_with_fallback(key, locale, locale, replace)
    }

    /// [`get`](Self::get), trying `fallback` after `locale`.
    #[must_use]
    pub fn get_with_fallback(
        &self,
        key: &str,
        locale: &str,
        fallback: &str,
        replace: &[(&str, &str)],
    ) -> String {
        let line = self
            .find(key, locale)
            .or_else(|| self.find(key, fallback))
            .unwrap_or_else(|| key.to_owned());
        make_replacements(&line, replace)
    }

    /// The translation of `key` that fits `count`, with `:count` and the placeholders replaced.
    ///
    /// The translation lists its forms separated by `|`, such as `one post|:count posts`. A form
    /// may start with the counts it's for: `{0}` for exactly zero, `[2,10]` for two to ten, and
    /// `[11,*]` for eleven or more. Without them, the locale's plural rules pick the form.
    #[must_use]
    pub fn choice(
        &self,
        key: &str,
        count: i64,
        locale: &str,
        fallback: &str,
        replace: &[(&str, &str)],
    ) -> String {
        let (line, line_locale) = match self.find(key, locale) {
            Some(line) => (line, locale),
            None => match self.find(key, fallback) {
                Some(line) => (line, fallback),
                None => (key.to_owned(), locale),
            },
        };
        let chosen = choose(&line, count, line_locale);
        let count = count.to_string();
        let mut replace = replace.to_vec();
        if !replace.iter().any(|(name, _)| *name == "count") {
            replace.push(("count", &count));
        }
        make_replacements(&chosen, &replace)
    }

    /// The translation of `key` in `locale` as it is written, or `None`.
    fn find(&self, key: &str, locale: &str) -> Option<String> {
        if !is_plain(locale) {
            return None;
        }
        let (namespace, rest) = match key.split_once("::") {
            Some((namespace, rest)) => (Some(namespace), rest),
            None => (None, key),
        };

        if namespace.is_none()
            && let Some(Value::String(line)) = self
                .file(&self.directory.join(format!("{locale}.json")))
                .as_deref()
                .and_then(|table| table.get(rest))
        {
            return Some(line.clone());
        }

        let (group, item) = rest.split_once('.')?;
        if !is_plain(group) {
            return None;
        }

        let files: Vec<Option<Arc<Value>>> = match namespace {
            Some(namespace) => {
                let source = self.namespaces.get(namespace)?;
                let path = format!("{locale}/{group}.json");
                vec![
                    self.file(&self.directory.join("vendor").join(namespace).join(&path)),
                    self.source_file(namespace, source, &path),
                ]
            }
            None => vec![self.file(&self.directory.join(locale).join(format!("{group}.json")))],
        };

        files
            .into_iter()
            .flatten()
            .find_map(|file| match lookup(&file, item) {
                Some(Value::String(line)) => Some(line.clone()),
                _ => None,
            })
    }

    fn source_file(&self, namespace: &str, source: &LangSource, path: &str) -> Option<Arc<Value>> {
        match source {
            LangSource::Directory(directory) => self.file(&directory.join(path)),
            LangSource::Embedded(files) => {
                let key = format!("embedded:{namespace}:{path}");
                self.cached(&key, true, || files.get(path).map(<[u8]>::to_vec))
            }
        }
    }

    fn file(&self, path: &Path) -> Option<Arc<Value>> {
        let key = path.to_string_lossy().into_owned();
        self.cached(&key, self.cache_directories, || std::fs::read(path).ok())
    }

    fn cached(
        &self,
        key: &str,
        cache: bool,
        read: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Arc<Value>> {
        if cache
            && let Some(found) = self
                .cache
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(key)
        {
            return found.clone();
        }

        let parsed = read().and_then(|bytes| match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) => Some(Arc::new(value)),
            Err(error) => {
                tracing::warn!(file = key, %error, "A translation file isn't valid JSON");
                None
            }
        });
        if cache {
            self.cache
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.to_owned(), parsed.clone());
        }
        parsed
    }
}

impl fmt::Debug for Translator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Translator")
            .field("namespaces", &self.namespaces.keys().collect::<Vec<_>>())
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

/// The translation of `key` in the current locale. Outside an application context, or without the
/// provider, the key comes back as it is.
///
/// A text that the language files here don't translate is looked up in Laravel's own
/// translations, as `laravel::lang::get!` does: `trans("Welcome back")` reads the application's
/// `lang/es.json` and the files that packages register.
#[must_use]
pub fn trans(key: &str) -> String {
    trans_with(key, [])
}

/// The translation of `key` in the current locale, with its placeholders replaced. `:name` becomes
/// the value of `name`, `:Name` the value with a capital first letter, and `:NAME` the value in
/// capitals.
#[must_use]
pub fn trans_with<'a>(key: &str, replace: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let replace: Vec<(&str, &str)> = replace.into_iter().collect();
    let line = current().and_then(|(translator, locale, fallback)| {
        translator
            .find(key, &locale)
            .or_else(|| laravel_line(key))
            .or_else(|| translator.find(key, &fallback))
    });

    make_replacements(line.as_deref().unwrap_or(key), &replace)
}

/// The translation of `key` that fits `count`, as [`Translator::choice`] picks it.
#[must_use]
pub fn trans_choice<'a>(
    key: &str,
    count: i64,
    replace: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let replace: Vec<(&str, &str)> = replace.into_iter().collect();
    match current() {
        Some((translator, locale, fallback)) => {
            translator.choice(key, count, &locale, &fallback, &replace)
        }
        None => {
            let count = count.to_string();
            let mut replace = replace;
            replace.push(("count", &count));
            make_replacements(key, &replace)
        }
    }
}

/// Whether `key` has a translation in the current locale or the fallback locale, here or among
/// Laravel's own.
#[must_use]
pub fn has(key: &str) -> bool {
    current().is_some_and(|(translator, locale, fallback)| {
        translator.has(key, &locale)
            || translator.has(key, &fallback)
            || laravel_line(key).is_some()
    })
}

/// The current locale, which is Laravel's: the one that `laravel::lang::set_locale` or
/// [`set_locale`] chose for this request, job, command, email or notification, or `APP_LOCALE`.
#[must_use]
pub fn locale() -> String {
    if Context::current().is_none() {
        return "en".to_owned();
    }
    let config = laravel::config();
    let chosen = laravel::lang::locale();
    if chosen != config.app.locale {
        return chosen;
    }

    // Nothing chose a locale, so it's the default one, which `with_config` may have changed for
    // the modules. A job that version 0.3 queued names the locale it was dispatched in itself.
    context::get_hidden::<String>(LOCALE_KEY)
        .or_else(|| {
            config
                .get::<ModulesConfig>()
                .map(|config| config.locale.clone())
        })
        .unwrap_or(chosen)
}

/// Use another locale for the rest of the current request, job or command, such as one a
/// middleware read from the user's settings. It is `laravel::lang::set_locale`, so Laravel's own
/// messages follow it too. Outside an application context, nothing changes.
pub fn set_locale(locale: &str) {
    if Context::current().is_some() {
        laravel::lang::set_locale(locale);
    }
}

/// What Laravel's own translations say for `text` in the current locale, when they translate it:
/// the application's `lang/<locale>.json` and the files that packages register, with the locales
/// Laravel falls back to. They are keyed by the whole text, so a module's key finds nothing there.
fn laravel_line(text: &str) -> Option<String> {
    let line = laravel::lang::get!(text);

    (line != text).then_some(line)
}

/// Laravel's own `lang::choice!` for a view, whose placeholders are only known when it renders:
/// the form of `plural` for `count` in the current locale, with `:count` and the placeholders
/// replaced. A `count` among the placeholders is the number as the page writes it, such as `1,204`.
#[cfg(feature = "minijinja")]
pub(crate) fn laravel_choice(
    count: &dyn fmt::Display,
    singular: &str,
    plural: &str,
    replace: &[(&str, &str)],
) -> String {
    let written = replace.iter().find(|(name, _)| *name == "count");
    let line = if Context::current().is_none() {
        let count = count.to_string();
        let form = if count == "1" { singular } else { plural };
        make_replacements(
            form,
            &[(
                "count",
                written.map_or(count.as_str(), |(_, written)| written),
            )],
        )
    } else if let Some((_, written)) = written {
        laravel::lang::choice!(count, singular, plural, count = written)
    } else {
        laravel::lang::choice!(count, singular, plural)
    };

    make_replacements(&line, replace)
}

/// The application's translator, the current locale and the fallback locale.
fn current() -> Option<(Arc<Translator>, String, String)> {
    Context::current()?;
    let config = laravel::config();
    let translator = config.get::<Arc<Translator>>()?.clone();
    let fallback = config
        .get::<ModulesConfig>()
        .map_or_else(|| "en".to_owned(), |config| config.fallback_locale.clone());

    Some((translator, locale(), fallback))
}

/// Whether a part of a key may name a file: no separators and no dots.
fn is_plain(part: &str) -> bool {
    !part.is_empty() && !part.contains(['/', '\\', '.']) && part != ".."
}

/// The entry at `item`, a dotted path, in a file's JSON.
fn lookup<'a>(file: &'a Value, item: &str) -> Option<&'a Value> {
    if let Some(value) = file.get(item) {
        return Some(value);
    }
    item.split('.')
        .try_fold(file, |value, part| value.get(part))
}

/// Replace `:name`, `:Name` and `:NAME` in one pass, longest placeholder first, as PHP's `strtr`
/// does in Laravel's translator.
pub(crate) fn make_replacements(line: &str, replace: &[(&str, &str)]) -> String {
    if replace.is_empty() || !line.contains(':') {
        return line.to_owned();
    }

    let mut patterns: Vec<(String, String)> = Vec::new();
    for (name, value) in replace {
        patterns.push((format!(":{}", upper_first(name)), upper_first(value)));
        patterns.push((format!(":{}", name.to_uppercase()), value.to_uppercase()));
        patterns.push((format!(":{name}"), (*value).to_owned()));
    }
    patterns.sort_by_key(|(pattern, _)| std::cmp::Reverse(pattern.len()));

    let mut replaced = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(index) = rest.find(':') {
        replaced.push_str(&rest[..index]);
        rest = &rest[index..];
        match patterns
            .iter()
            .find(|(pattern, _)| rest.starts_with(pattern.as_str()))
        {
            Some((pattern, value)) => {
                replaced.push_str(value);
                rest = &rest[pattern.len()..];
            }
            None => {
                replaced.push(':');
                rest = &rest[1..];
            }
        }
    }
    replaced.push_str(rest);
    replaced
}

fn upper_first(value: &str) -> String {
    let mut characters = value.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

/// Pick the form of a translation that fits `count`, as Laravel's `MessageSelector` does.
pub(crate) fn choose(line: &str, count: i64, locale: &str) -> String {
    let segments: Vec<&str> = line.split('|').collect();

    for segment in &segments {
        if let Some(text) = explicit(segment, count) {
            return text.trim().to_owned();
        }
    }

    let stripped: Vec<&str> = segments
        .iter()
        .map(|segment| strip_condition(segment))
        .collect();
    let index = plural_index(locale, count);
    if stripped.len() == 1 || index >= stripped.len() {
        return stripped[0].trim().to_owned();
    }
    stripped[index].trim().to_owned()
}

/// The text of a segment written for counts that include `count`, such as `{0} No posts` or
/// `[2,*] :count posts`.
fn explicit(segment: &str, count: i64) -> Option<&str> {
    let segment = segment.trim_start();
    let (condition, text) = split_condition(segment)?;

    let matches = match condition.split_once(',') {
        Some((from, to)) => {
            let (from, to) = (from.trim(), to.trim());
            if to == "*" {
                from.parse::<i64>().is_ok_and(|from| count >= from)
            } else if from == "*" {
                to.parse::<i64>().is_ok_and(|to| count <= to)
            } else {
                matches!((from.parse::<i64>(), to.parse::<i64>()), (Ok(from), Ok(to)) if count >= from && count <= to)
            }
        }
        None => condition
            .trim()
            .parse::<i64>()
            .is_ok_and(|exact| exact == count),
    };
    matches.then_some(text)
}

fn split_condition(segment: &str) -> Option<(&str, &str)> {
    let opening = segment.chars().next()?;
    if opening != '{' && opening != '[' {
        return None;
    }
    let end = segment[1..].find(['}', ']'])? + 1;
    let condition = &segment[1..end];
    if condition.contains(['{', '[']) {
        return None;
    }
    Some((condition, &segment[end + 1..]))
}

fn strip_condition(segment: &str) -> &str {
    split_condition(segment.trim_start()).map_or(segment, |(_, text)| text)
}

/// Which form of a translation a count takes in a locale, from Laravel's `MessageSelector`.
pub(crate) fn plural_index(locale: &str, count: i64) -> usize {
    let language = if locale == "pt_BR" {
        locale
    } else {
        locale.split(['_', '-']).next().unwrap_or(locale)
    };
    let n = count.unsigned_abs();

    match language {
        "az" | "bo" | "dz" | "id" | "ja" | "jv" | "ka" | "km" | "kn" | "ko" | "ms" | "th"
        | "tr" | "vi" | "zh" => 0,
        "af" | "bn" | "bg" | "ca" | "da" | "de" | "el" | "en" | "eo" | "es" | "et" | "eu"
        | "fa" | "fi" | "fo" | "fur" | "fy" | "gl" | "gu" | "ha" | "he" | "hu" | "is" | "it"
        | "ku" | "lb" | "ml" | "mn" | "mr" | "nah" | "nb" | "ne" | "nl" | "nn" | "no" | "om"
        | "or" | "pa" | "pap" | "ps" | "pt" | "so" | "sq" | "sv" | "sw" | "ta" | "te" | "tk"
        | "ur" | "zu" => usize::from(n != 1),
        "am" | "bh" | "fil" | "fr" | "gun" | "hi" | "hy" | "ln" | "mg" | "nso" | "pt_BR" | "ti"
        | "wa" => usize::from(n > 1),
        "be" | "bs" | "hr" | "ru" | "sh" | "sr" | "uk" => {
            if n % 10 == 1 && n % 100 != 11 {
                0
            } else if (2..=4).contains(&(n % 10)) && !(10..20).contains(&(n % 100)) {
                1
            } else {
                2
            }
        }
        "cs" | "sk" => match n {
            1 => 0,
            2..=4 => 1,
            _ => 2,
        },
        "pl" => {
            if n == 1 {
                0
            } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                1
            } else {
                2
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translator() -> (Translator, PathBuf) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "app-modules-lang-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, contents: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        };
        write("app/lang/en.json", r#"{"Welcome back": "Welcome back!"}"#);
        write(
            "app/lang/en/messages.json",
            r#"{"hello": "Hello", "nav": {"home": "Home"}}"#,
        );
        write(
            "app/lang/vendor/blog/en/messages.json",
            r#"{"title": "Our blog"}"#,
        );
        write(
            "blog/en/messages.json",
            r#"{"title": "Blog", "welcome": "Welcome, :name", "posts": "{0} No posts|{1} one post|[2,*] :count posts"}"#,
        );
        write("blog/fr/messages.json", r#"{"title": "Le blog"}"#);

        let translator =
            Translator::new(root.join("app/lang")).namespace("blog", root.join("blog"));
        (translator, root)
    }

    #[test]
    fn keys_find_module_and_application_translations() {
        let (translator, root) = translator();

        assert_eq!(translator.get("messages.hello", "en", &[]), "Hello");
        assert_eq!(translator.get("messages.nav.home", "en", &[]), "Home");
        assert_eq!(translator.get("Welcome back", "en", &[]), "Welcome back!");
        assert_eq!(
            translator.get("blog::messages.welcome", "en", &[("name", "Taylor")]),
            "Welcome, Taylor"
        );
        assert_eq!(translator.get("blog::messages.title", "fr", &[]), "Le blog");
        assert_eq!(
            translator.get("blog::messages.missing", "en", &[]),
            "blog::messages.missing"
        );
        assert_eq!(
            translator.get("shop::messages.title", "en", &[]),
            "shop::messages.title"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_application_overrides_a_module_translation_in_lang_vendor() {
        let (translator, root) = translator();

        assert_eq!(
            translator.get("blog::messages.title", "en", &[]),
            "Our blog"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_missing_translation_falls_back_to_the_fallback_locale() {
        let (translator, root) = translator();

        assert_eq!(
            translator.get_with_fallback("blog::messages.welcome", "fr", "en", &[("name", "Ana")]),
            "Welcome, Ana"
        );
        assert!(!translator.has("blog::messages.welcome", "fr"));
        assert!(translator.has("blog::messages.welcome", "en"));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keys_cant_reach_outside_the_language_directories() {
        let (translator, root) = translator();

        assert_eq!(
            translator.get("../blog/en/messages.title", "en", &[]),
            "../blog/en/messages.title"
        );
        assert_eq!(
            translator.get("blog::messages.title", "../en", &[]),
            "blog::messages.title"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn placeholders_are_replaced_in_three_cases_longest_first() {
        assert_eq!(
            make_replacements(
                ":name, :Name, :NAME, :name_full, :missing",
                &[("name", "taylor"), ("name_full", "taylor otwell")]
            ),
            "taylor, Taylor, TAYLOR, taylor otwell, :missing"
        );
        assert_eq!(
            make_replacements("no placeholders", &[("name", "x")]),
            "no placeholders"
        );
    }

    #[test]
    fn choices_follow_explicit_counts_then_plural_rules() {
        let line = "{0} No posts|[1,1] One post|[2,9] A few posts|[10,*] Many posts";
        assert_eq!(choose(line, 0, "en"), "No posts");
        assert_eq!(choose(line, 1, "en"), "One post");
        assert_eq!(choose(line, 5, "en"), "A few posts");
        assert_eq!(choose(line, 50, "en"), "Many posts");

        assert_eq!(choose("apple|apples", 1, "en"), "apple");
        assert_eq!(choose("apple|apples", 2, "en"), "apples");
        assert_eq!(choose("apple|apples", 0, "en"), "apples");
        assert_eq!(choose("pomme|pommes", 0, "fr"), "pomme");
        assert_eq!(choose("only one form", 9, "en"), "only one form");
        assert_eq!(choose("[*,0] none|[1,*] some", -3, "en"), "none");
    }

    #[test]
    fn choice_replaces_the_count() {
        let (translator, root) = translator();

        assert_eq!(
            translator.choice("blog::messages.posts", 0, "en", "en", &[]),
            "No posts"
        );
        assert_eq!(
            translator.choice("blog::messages.posts", 1, "en", "en", &[]),
            "one post"
        );
        assert_eq!(
            translator.choice("blog::messages.posts", 7, "en", "en", &[]),
            "7 posts"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plural_rules_of_other_languages() {
        let forms =
            |locale: &str| [1, 2, 5, 21, 22, 25, 111].map(|count| plural_index(locale, count));

        assert_eq!(forms("ru"), [0, 1, 2, 0, 1, 2, 2]);
        assert_eq!(forms("pl"), [0, 1, 2, 2, 1, 2, 2]);
        assert_eq!(forms("cs"), [0, 1, 2, 2, 2, 2, 2]);
        assert_eq!(forms("ja"), [0; 7]);
        assert_eq!(forms("en_GB"), [0, 1, 1, 1, 1, 1, 1]);
        assert_eq!(plural_index("pt_BR", 0), 0);
        assert_eq!(plural_index("pt", 0), 1);
    }
}
