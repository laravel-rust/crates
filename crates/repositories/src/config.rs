use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use laravel::config::Env;

use crate::Error;
use crate::fields::Operator;
use crate::presenter::Serializer;

/// The package's settings, the counterpart of the PHP package's `config/repository.php`.
///
/// [`RepositoryServiceProvider`](crate::RepositoryServiceProvider) reads them from the
/// `REPOSITORY_*` variables. Change them in your application's `with_config` callback:
///
/// ```
/// use laravel_repositories::{CacheMethod, RepositoryConfig};
///
/// let mut config = RepositoryConfig::default();
/// config.cache.enabled = true;
/// config.cache.minutes = 90;
/// config.cache.only = Some(vec![CacheMethod::All, CacheMethod::Paginate]);
/// config.criteria.params.search = "q".to_owned();
///
/// assert!(config.cache.allows(CacheMethod::All));
/// assert!(!config.cache.allows(CacheMethod::Find));
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct RepositoryConfig {
    /// How many models a page holds when `paginate` isn't given a number.
    pub pagination_limit: u64,
    /// The cache of repository reads.
    pub cache: CacheConfig,
    /// What `RequestCriteria` reads from the query string.
    pub criteria: CriteriaConfig,
    /// What `FractalPresenter` reads and writes.
    pub fractal: FractalConfig,
    /// Where the `make:*` commands write.
    pub generator: GeneratorConfig,
}

/// The cache of repository reads.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheConfig {
    /// Whether cacheable repositories cache their reads. Off unless `REPOSITORY_CACHE_ENABLED` is
    /// set, as in the PHP package's config file.
    pub enabled: bool,
    /// How long a read stays cached, in minutes.
    pub minutes: u64,
    /// The cache store that holds the reads, or `None` for the default store.
    pub store: Option<String>,
    /// When writes clear a repository's cached reads.
    pub clean: CleanConfig,
    /// The query parameter that makes a request skip the cache, such as `?skipCache=true`.
    pub skip_param: String,
    /// The only methods that are cached, or `None` for every cacheable method.
    pub only: Option<Vec<CacheMethod>>,
    /// The methods that aren't cached, when `only` isn't set.
    pub except: Option<Vec<CacheMethod>>,
}

/// When writes through a repository clear its cached reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanConfig {
    /// Whether writes clear the cache at all.
    pub enabled: bool,
    /// Whether `create`, and `update_or_create` when it creates, clear it.
    pub on_create: bool,
    /// Whether `update`, `update_or_create` and `sync` clear it.
    pub on_update: bool,
    /// Whether `delete` and `delete_where` clear it.
    pub on_delete: bool,
}

/// What `RequestCriteria` reads from the query string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriteriaConfig {
    /// The conditions that the `searchFields` parameter may ask for.
    pub accepted_conditions: Vec<Operator>,
    /// The names of the query parameters.
    pub params: CriteriaParams,
}

/// The names of the query parameters `RequestCriteria` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriteriaParams {
    /// The searched value, or `field:value` pairs: `search`.
    pub search: String,
    /// The fields to search, with their conditions: `searchFields`.
    pub search_fields: String,
    /// Whether the searched fields are joined with `and` or `or`: `searchJoin`.
    pub search_join: String,
    /// The fields the results show: `filter`.
    pub filter: String,
    /// The fields to sort by: `orderBy`.
    pub order_by: String,
    /// The directions to sort in: `sortedBy`.
    pub sorted_by: String,
    /// The relations to load: `with`.
    pub with: String,
    /// The relations to count: `withCount`.
    pub with_count: String,
}

/// What `FractalPresenter` reads and writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FractalConfig {
    /// The query parameter that names the includes a client asks for: `include`.
    pub include_param: String,
    /// How presented results are wrapped.
    pub serializer: Serializer,
}

/// Where the `make:*` commands write, relative to the application's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratorConfig {
    /// The directory the paths below are in. `src` by default.
    pub base_path: PathBuf,
    /// A directory of stubs that replace the package's own, such as `stubs/repositories`. A stub
    /// that the directory doesn't have comes from the package.
    pub stubs_path: Option<PathBuf>,
    /// The module of each kind of file, inside `base_path`.
    pub paths: GeneratorPaths,
}

/// The module of each kind of file the generators write, such as `repositories` for
/// `src/repositories/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratorPaths {
    /// Models (the PHP package's `Entities`).
    pub models: String,
    /// Repository implementations.
    pub repositories: String,
    /// Repository traits (the PHP package's interfaces).
    pub interfaces: String,
    /// Transformers.
    pub transformers: String,
    /// Presenters.
    pub presenters: String,
    /// Validators.
    pub validators: String,
    /// Handlers (the PHP package's controllers).
    pub controllers: String,
    /// The container bindings (the PHP package's `RepositoryServiceProvider`).
    pub bindings: String,
    /// Criteria.
    pub criteria: String,
}

/// A repository method whose reads can be cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CacheMethod {
    /// `all` and `get`.
    All,
    /// `paginate`.
    Paginate,
    /// `find`.
    Find,
    /// `find_by_field`.
    FindByField,
    /// `find_where`.
    FindWhere,
    /// `get_by_criteria`.
    GetByCriteria,
}

impl CacheMethod {
    /// Every cacheable method.
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Paginate,
        Self::Find,
        Self::FindByField,
        Self::FindWhere,
        Self::GetByCriteria,
    ];

    /// The method's name in Rust, such as `find_by_field`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Paginate => "paginate",
            Self::Find => "find",
            Self::FindByField => "find_by_field",
            Self::FindWhere => "find_where",
            Self::GetByCriteria => "get_by_criteria",
        }
    }
}

impl fmt::Display for CacheMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Reads a method's Rust name (`find_by_field`) or the PHP package's (`findByField`).
impl FromStr for CacheMethod {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let wanted = name.trim().replace('_', "").to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|method| method.name().replace('_', "") == wanted)
            .ok_or_else(|| Error::InvalidSetting {
                setting: "REPOSITORY_CACHE_ONLY or REPOSITORY_CACHE_EXCEPT",
                problem: format!(
                    "`{name}` isn't a cacheable method; use all, paginate, find, find_by_field, find_where or get_by_criteria"
                ),
            })
    }
}

impl Default for RepositoryConfig {
    fn default() -> Self {
        Self {
            pagination_limit: 15,
            cache: CacheConfig::default(),
            criteria: CriteriaConfig::default(),
            fractal: FractalConfig::default(),
            generator: GeneratorConfig::default(),
        }
    }
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            minutes: 30,
            store: None,
            clean: CleanConfig::default(),
            skip_param: "skipCache".to_owned(),
            only: None,
            except: None,
        }
    }
}

impl Default for CleanConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            on_create: true,
            on_update: true,
            on_delete: true,
        }
    }
}

impl Default for CriteriaConfig {
    fn default() -> Self {
        Self {
            accepted_conditions: vec![Operator::Equals, Operator::Like, Operator::In],
            params: CriteriaParams::default(),
        }
    }
}

impl Default for CriteriaParams {
    fn default() -> Self {
        Self {
            search: "search".to_owned(),
            search_fields: "searchFields".to_owned(),
            search_join: "searchJoin".to_owned(),
            filter: "filter".to_owned(),
            order_by: "orderBy".to_owned(),
            sorted_by: "sortedBy".to_owned(),
            with: "with".to_owned(),
            with_count: "withCount".to_owned(),
        }
    }
}

impl Default for FractalConfig {
    fn default() -> Self {
        Self {
            include_param: "include".to_owned(),
            serializer: Serializer::DataArray,
        }
    }
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self {
            base_path: PathBuf::from("src"),
            stubs_path: None,
            paths: GeneratorPaths::default(),
        }
    }
}

impl Default for GeneratorPaths {
    fn default() -> Self {
        Self {
            models: "models".to_owned(),
            repositories: "repositories".to_owned(),
            interfaces: "repositories".to_owned(),
            transformers: "transformers".to_owned(),
            presenters: "presenters".to_owned(),
            validators: "validators".to_owned(),
            controllers: "http/handlers".to_owned(),
            bindings: "repositories".to_owned(),
            criteria: "criteria".to_owned(),
        }
    }
}

impl CacheConfig {
    /// Whether this configuration caches `method`: caching is on, and `only` lists the method or,
    /// without `only`, `except` doesn't.
    #[must_use]
    pub fn allows(&self, method: CacheMethod) -> bool {
        self.enabled && allowed(method, self.only.as_deref(), self.except.as_deref())
    }
}

/// Whether `only` lists `method` or, without `only`, `except` doesn't.
pub(crate) fn allowed(
    method: CacheMethod,
    only: Option<&[CacheMethod]>,
    except: Option<&[CacheMethod]>,
) -> bool {
    match (only, except) {
        (Some(only), _) => only.contains(&method),
        (None, Some(except)) => !except.contains(&method),
        (None, None) => true,
    }
}

impl RepositoryConfig {
    /// Reads the `REPOSITORY_*` variables. A variable that isn't set keeps its default.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first variable whose value the package can't use, such as a
    /// cache method or a condition it doesn't know.
    pub fn from_env(env: &Env) -> Result<Self, Error> {
        let defaults = Self::default();
        let text = |key: &str| {
            env.get::<String>(key)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let flag = |key: &str, default: bool| env.get::<bool>(key).unwrap_or(default);
        let list = |key: &str| {
            text(key).map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
        };
        let methods = |key: &str| -> Result<Option<Vec<CacheMethod>>, Error> {
            list(key)
                .map(|names| names.iter().map(|name| name.parse()).collect())
                .transpose()
        };
        let param = |key: &str, default: String| text(key).unwrap_or(default);

        let accepted_conditions = match list("REPOSITORY_CRITERIA_ACCEPTED_CONDITIONS") {
            Some(names) => names
                .iter()
                .map(|name| {
                    name.parse::<Operator>().map_err(|_| Error::InvalidSetting {
                        setting: "REPOSITORY_CRITERIA_ACCEPTED_CONDITIONS",
                        problem: format!(
                            "`{name}` isn't a condition; use =, !=, <, <=, >, >=, like, ilike, in or between"
                        ),
                    })
                })
                .collect::<Result<_, _>>()?,
            None => defaults.criteria.accepted_conditions,
        };

        let serializer = match text("REPOSITORY_FRACTAL_SERIALIZER") {
            Some(name) => name.parse()?,
            None => defaults.fractal.serializer,
        };

        let params = defaults.criteria.params;
        let config = Self {
            pagination_limit: env
                .get::<u64>("REPOSITORY_PAGINATION_LIMIT")
                .unwrap_or(defaults.pagination_limit),
            cache: CacheConfig {
                enabled: flag("REPOSITORY_CACHE_ENABLED", false),
                minutes: env
                    .get::<u64>("REPOSITORY_CACHE_MINUTES")
                    .unwrap_or(defaults.cache.minutes),
                store: text("REPOSITORY_CACHE_STORE"),
                clean: CleanConfig {
                    enabled: flag("REPOSITORY_CACHE_CLEAN_ENABLED", true),
                    on_create: flag("REPOSITORY_CACHE_CLEAN_ON_CREATE", true),
                    on_update: flag("REPOSITORY_CACHE_CLEAN_ON_UPDATE", true),
                    on_delete: flag("REPOSITORY_CACHE_CLEAN_ON_DELETE", true),
                },
                skip_param: param("REPOSITORY_CACHE_SKIP_PARAM", defaults.cache.skip_param),
                only: methods("REPOSITORY_CACHE_ONLY")?,
                except: methods("REPOSITORY_CACHE_EXCEPT")?,
            },
            criteria: CriteriaConfig {
                accepted_conditions,
                params: CriteriaParams {
                    search: param("REPOSITORY_SEARCH_PARAM", params.search),
                    search_fields: param("REPOSITORY_SEARCH_FIELDS_PARAM", params.search_fields),
                    search_join: param("REPOSITORY_SEARCH_JOIN_PARAM", params.search_join),
                    filter: param("REPOSITORY_FILTER_PARAM", params.filter),
                    order_by: param("REPOSITORY_ORDER_BY_PARAM", params.order_by),
                    sorted_by: param("REPOSITORY_SORTED_BY_PARAM", params.sorted_by),
                    with: param("REPOSITORY_WITH_PARAM", params.with),
                    with_count: param("REPOSITORY_WITH_COUNT_PARAM", params.with_count),
                },
            },
            fractal: FractalConfig {
                include_param: param("REPOSITORY_INCLUDE_PARAM", defaults.fractal.include_param),
                serializer,
            },
            generator: GeneratorConfig {
                base_path: text("REPOSITORY_GENERATOR_BASE_PATH")
                    .map_or(defaults.generator.base_path, PathBuf::from),
                stubs_path: text("REPOSITORY_GENERATOR_STUBS_PATH").map(PathBuf::from),
                paths: defaults.generator.paths,
            },
        };

        config.validate()?;
        Ok(config)
    }

    /// Checks the settings.
    ///
    /// # Errors
    ///
    /// Returns an error naming the first setting the package can't work with.
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |setting, problem: &str| Error::InvalidSetting {
            setting,
            problem: problem.to_owned(),
        };

        if self.pagination_limit == 0 {
            return Err(invalid(
                "REPOSITORY_PAGINATION_LIMIT",
                "a page must hold at least one model",
            ));
        }
        if self.cache.minutes == 0 && self.cache.enabled {
            return Err(invalid(
                "REPOSITORY_CACHE_MINUTES",
                "a cached read must live at least one minute",
            ));
        }

        let params = &self.criteria.params;
        let names = [
            ("REPOSITORY_SEARCH_PARAM", &params.search),
            ("REPOSITORY_SEARCH_FIELDS_PARAM", &params.search_fields),
            ("REPOSITORY_SEARCH_JOIN_PARAM", &params.search_join),
            ("REPOSITORY_FILTER_PARAM", &params.filter),
            ("REPOSITORY_ORDER_BY_PARAM", &params.order_by),
            ("REPOSITORY_SORTED_BY_PARAM", &params.sorted_by),
            ("REPOSITORY_WITH_PARAM", &params.with),
            ("REPOSITORY_WITH_COUNT_PARAM", &params.with_count),
            ("REPOSITORY_INCLUDE_PARAM", &self.fractal.include_param),
            ("REPOSITORY_CACHE_SKIP_PARAM", &self.cache.skip_param),
        ];
        for (setting, name) in names {
            if name.trim().is_empty() {
                return Err(invalid(setting, "a query parameter needs a name"));
            }
        }
        for (index, (setting, name)) in names.iter().enumerate() {
            if names[..index].iter().any(|(_, other)| other == name) {
                return Err(invalid(
                    setting,
                    &format!("another parameter is also named `{name}`"),
                ));
            }
        }

        let paths = &self.generator.paths;
        for (setting, path) in [
            ("generator.paths.models", &paths.models),
            ("generator.paths.repositories", &paths.repositories),
            ("generator.paths.interfaces", &paths.interfaces),
            ("generator.paths.transformers", &paths.transformers),
            ("generator.paths.presenters", &paths.presenters),
            ("generator.paths.validators", &paths.validators),
            ("generator.paths.controllers", &paths.controllers),
            ("generator.paths.bindings", &paths.bindings),
            ("generator.paths.criteria", &paths.criteria),
        ] {
            let valid = !path.is_empty()
                && path.split('/').all(|segment| {
                    !segment.is_empty()
                        && segment.chars().all(|character| {
                            character.is_ascii_lowercase()
                                || character.is_ascii_digit()
                                || character == '_'
                        })
                        && !segment.starts_with(|character: char| character.is_ascii_digit())
                });
            if !valid {
                return Err(invalid(
                    setting,
                    "use Rust module names separated by `/`, such as `repositories` or `http/handlers`",
                ));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_read_both_spellings() {
        assert_eq!(
            "findByField".parse::<CacheMethod>().unwrap(),
            CacheMethod::FindByField
        );
        assert_eq!(
            "find_by_field".parse::<CacheMethod>().unwrap(),
            CacheMethod::FindByField
        );
        assert_eq!(
            " getByCriteria ".parse::<CacheMethod>().unwrap(),
            CacheMethod::GetByCriteria
        );
        assert!("delete".parse::<CacheMethod>().is_err());
    }

    #[test]
    fn only_wins_over_except() {
        let mut cache = CacheConfig {
            enabled: true,
            ..CacheConfig::default()
        };
        assert!(cache.allows(CacheMethod::Find));

        cache.except = Some(vec![CacheMethod::Find]);
        assert!(!cache.allows(CacheMethod::Find));
        assert!(cache.allows(CacheMethod::All));

        cache.only = Some(vec![CacheMethod::Find]);
        assert!(cache.allows(CacheMethod::Find));
        assert!(!cache.allows(CacheMethod::All));

        cache.enabled = false;
        assert!(!cache.allows(CacheMethod::Find));
    }

    #[test]
    fn the_defaults_are_valid() {
        RepositoryConfig::default().validate().unwrap();
    }

    #[test]
    fn two_parameters_cant_share_a_name() {
        let mut config = RepositoryConfig::default();
        config.criteria.params.filter = "search".to_owned();
        let error = config.validate().unwrap_err().to_string();
        assert!(error.contains("REPOSITORY_FILTER_PARAM"), "{error}");
    }

    #[test]
    fn generator_paths_are_module_paths() {
        let mut config = RepositoryConfig::default();
        config.generator.paths.models = "../escape".to_owned();
        assert!(config.validate().is_err());
        config.generator.paths.models = "domain/models".to_owned();
        config.validate().unwrap();
    }
}
