//! `make:chart`: writes a module with a chart to start from.

use std::fs;
use std::path::Path;

use laravel::console::{Console, command};

use crate::{ChartsConfig, Error, Library};

/// Names that can't be the name of a module.
const KEYWORDS: [&str; 24] = [
    "as", "async", "await", "box", "break", "const", "crate", "dyn", "else", "enum", "fn", "for",
    "if", "impl", "in", "loop", "match", "mod", "move", "self", "super", "trait", "type", "use",
];

/// Create a chart to start from.
///
/// Writes a module named after the chart into src/charts, with a function that returns a
/// chart of the library, and adds the module to src/charts/mod.rs. Without a library, the
/// one in CHARTS_DEFAULT_LIBRARY is used.
#[command("make:chart")]
pub async fn make_chart(
    /// The name of the chart, such as SalesChart
    name: String,
    /// The library: apexcharts, billboard, chartjs, echarts, frappe, fusioncharts, highcharts or lightweightcharts
    library: Option<String>,
    /// Replace the chart when it already exists
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    console.line("[Charts] Creating chart...");

    let (library, base_path) = {
        let config = laravel::config();
        let library = match library {
            Some(library) => library.parse::<Library>()?,
            None => config
                .get::<ChartsConfig>()
                .map_or(Ok(Library::ChartJs), ChartsConfig::library)?,
        };

        (library, config.app.base_path.clone())
    };

    let location = scaffold(&base_path, &name, library, force)?;

    console.info(format!("[Charts] Chart created! - Location: {location}"));

    if !declares_charts(&base_path) {
        console.line("Add `pub mod charts;` to src/lib.rs to use it.");
    }

    Ok(())
}

/// Writes the chart's module under `base_path` and returns where it went, relative to it.
pub(crate) fn scaffold(
    base_path: &Path,
    name: &str,
    library: Library,
    force: bool,
) -> Result<String, Error> {
    let module = module_name(name)?;
    let directory = base_path.join("src").join("charts");
    let file = directory.join(format!("{module}.rs"));
    let location = format!("src/charts/{module}.rs");

    if file.exists() && !force {
        return Err(Error::AlreadyExists(location));
    }

    let write = |path: &Path, contents: &str| {
        fs::write(path, contents).map_err(|error| Error::Write {
            path: path.display().to_string(),
            reason: error.to_string(),
        })
    };

    fs::create_dir_all(&directory).map_err(|error| Error::Write {
        path: directory.display().to_string(),
        reason: error.to_string(),
    })?;

    write(&file, &stub(&module, library))?;

    // The module is declared where the application declares its other charts: in
    // `src/charts.rs` when there is one, and otherwise in `src/charts/mod.rs`.
    let single_file = base_path.join("src").join("charts.rs");
    let declarations = if single_file.exists() {
        single_file
    } else {
        directory.join("mod.rs")
    };

    let declaration = format!("pub mod {module};");
    let existing = fs::read_to_string(&declarations).unwrap_or_default();

    if !existing.lines().any(|line| line.trim() == declaration) {
        let mut contents = existing;
        if contents.is_empty() {
            contents.push_str("//! The application's charts.\n\n");
        } else if !contents.ends_with('\n') {
            contents.push('\n');
        }
        contents.push_str(&declaration);
        contents.push('\n');

        write(&declarations, &contents)?;
    }

    Ok(location)
}

/// Whether the application's library already has a `charts` module.
fn declares_charts(base_path: &Path) -> bool {
    fs::read_to_string(base_path.join("src").join("lib.rs")).is_ok_and(|source| {
        source
            .lines()
            .map(str::trim)
            .any(|line| line == "mod charts;" || line.ends_with(" mod charts;"))
    })
}

/// The name of the module for a chart: `SalesChart` and `sales_chart` are both `sales_chart`.
pub(crate) fn module_name(name: &str) -> Result<String, Error> {
    let invalid = || Error::InvalidName(name.to_owned());
    let characters: Vec<char> = name.chars().collect();

    let starts_with_a_letter = characters.first().is_some_and(char::is_ascii_alphabetic);
    let only_word_characters = characters
        .iter()
        .all(|character| character.is_ascii_alphanumeric() || *character == '_');

    if !starts_with_a_letter || !only_word_characters {
        return Err(invalid());
    }

    let mut module = String::with_capacity(name.len() + 4);
    for (index, character) in characters.iter().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            let previous = characters[index - 1];
            let next_is_lowercase = characters
                .get(index + 1)
                .is_some_and(char::is_ascii_lowercase);

            // A new word starts after a lowercase letter or digit, and at the last capital of a run of them.
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_is_lowercase)
            {
                module.push('_');
            }
        }
        module.push(character.to_ascii_lowercase());
    }

    if KEYWORDS.contains(&module.as_str()) {
        return Err(invalid());
    }

    Ok(module)
}

/// The source of a new chart's module.
fn stub(module: &str, library: Library) -> String {
    let key = library.key();
    let name = library.name();
    let kind = match library {
        Library::FusionCharts | Library::Highcharts => "column",
        Library::ApexCharts
        | Library::Billboard
        | Library::ChartJs
        | Library::ECharts
        | Library::Frappe => "bar",
        Library::LightweightCharts => "line",
    };
    let kind = if library == Library::FusionCharts {
        "column2d"
    } else {
        kind
    };
    let labels = if library == Library::LightweightCharts {
        r#"["2026-01-05", "2026-01-06", "2026-01-07"]"#
    } else {
        r#"["Jan", "Feb", "Mar"]"#
    };

    format!(
        r#"//! The `{module}` chart, drawn with {name}.

use laravel_charts::{key}::Chart;

/// Builds the chart.
///
/// Put here what every use of the chart shares: its id, title, size and colors. The labels
/// and the datasets usually come from the handler that shows the chart:
///
/// ```ignore
/// use laravel_charts::{key}::Dataset;
///
/// let chart = {module}()
///     .labels({labels})
///     .dataset(Dataset::new("Users", "{kind}", [10, 20, 30]));
///
/// view("dashboard", data! {{ chart }})
/// ```
///
/// In the view, `{{{{ render_chart(chart) }}}}` prints the chart. {name} itself is not part of the
/// package: load its script on the page before the chart.
#[must_use]
pub fn {module}() -> Chart {{
    Chart::new().id("{module}")
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_name_becomes_a_module_name() {
        for (name, module) in [
            ("SalesChart", "sales_chart"),
            ("sales_chart", "sales_chart"),
            ("Sales", "sales"),
            ("HTTPErrors", "http_errors"),
            ("Top10Users", "top10_users"),
            ("latestUsers", "latest_users"),
            ("Q4", "q4"),
        ] {
            assert_eq!(module_name(name).as_deref(), Ok(module), "{name}");
        }
    }

    #[test]
    fn a_name_that_cannot_be_a_module_is_refused() {
        for name in [
            "",
            "9lives",
            "sales-chart",
            "sales chart",
            "../../etc/passwd",
            "a.b",
            "Type",
            "mod",
            "_x",
            "é",
        ] {
            assert_eq!(
                module_name(name),
                Err(Error::InvalidName(name.to_owned())),
                "{name}"
            );
        }
    }

    #[test]
    fn every_library_has_a_stub_that_names_its_module() {
        for library in Library::ALL {
            let stub = stub("sales_chart", library);

            assert!(stub.contains(&format!("use laravel_charts::{}::Chart;", library.key())));
            assert!(stub.contains("pub fn sales_chart() -> Chart {"));
            assert!(stub.contains(r#"Chart::new().id("sales_chart")"#));
            assert!(stub.contains("{{ render_chart(chart) }}"));
        }
    }
}
