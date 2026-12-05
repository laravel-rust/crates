//! Zips built inside a booted application and read back with an independent zip reader.

use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use laravel::foundation::ApplicationBuilder;
use laravel::http::client;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use laravel_zipstream::{Compression, Conflict, Zip, ZipstreamConfig, ZipstreamServiceProvider};
use zip::CompressionMethod;
use zip::extra_fields::ExtraField;

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ZipstreamServiceProvider);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/download", async || {
                    Zip::create("package.zip")
                        .add_raw("Hello world", "hello.txt")
                        .add_raw("# Readme", "docs/readme.md")
                });
                route.get("/sized", async || -> laravel::Result<Zip> {
                    Zip::create("exports/package.zip")
                        .add_raw("Hello world", "hello.txt")
                        .add_raw("# Readme", "docs/readme.md")
                        .checked()
                        .await
                });
                route.get("/missing", async || {
                    Zip::create("broken.zip")
                        .add_raw("sent before the missing file is reached", "first.txt")
                        .add("/definitely/not/here.pdf")
                });
                route.get("/unusable", async || {
                    Zip::create("broken.zip").add_raw("hello", "../..")
                });
                route.get("/checked", async || -> laravel::Result<Zip> {
                    Zip::create("broken.zip")
                        .add("/definitely/not/here.pdf")
                        .checked()
                        .await
                });
                route.get("/changed", async || -> laravel::Result<Zip> {
                    let path = scratch("changed").join("report.txt");
                    let zip = Zip::create("changed.zip").add(&path).checked().await?;

                    // The file grows after the zip's size was worked out.
                    std::fs::write(&path, "now a good deal longer than it was")?;

                    Ok(zip)
                });
            });
        })
}

fn create() -> Application {
    configure().create()
}

/// Where one test keeps its files.
fn scratch(test: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test)
}

/// An empty folder of its own for one test's files.
fn folder(test: &str) -> PathBuf {
    let folder = scratch(test);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

async fn bytes_of(zip: Zip) -> laravel::Result<Vec<u8>> {
    let mut chunks = std::pin::pin!(zip.into_stream());
    let mut bytes = Vec::new();

    while let Some(chunk) = chunks.try_next().await? {
        bytes.extend_from_slice(&chunk);
    }

    Ok(bytes)
}

/// Every file in a zip, in order, as (name, contents). Reading a file checks its checksum.
fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a valid zip");
    let mut files = Vec::new();

    for index in 0..archive.len() {
        let mut file = archive.by_index(index).expect("a readable entry");
        let name = file.name().expect("a name in UTF-8").into_owned();
        let mut contents = Vec::new();
        file.read_to_end(&mut contents)
            .expect("contents that match their checksum");
        files.push((name, contents));
    }

    files
}

fn names(bytes: &[u8]) -> Vec<String> {
    unzip(bytes).into_iter().map(|(name, _)| name).collect()
}

fn file(name: &str, contents: &str) -> (String, Vec<u8>) {
    (name.to_owned(), contents.as_bytes().to_vec())
}

#[laravel::test(app = create)]
async fn a_zip_holds_files_from_every_kind_of_source(_app: Application) -> laravel::Result<()> {
    let folder = folder("every-source");
    std::fs::write(folder.join("Some File.pdf"), b"%PDF local file").unwrap();
    std::fs::write(folder.join("data.xlsx"), b"spreadsheet").unwrap();

    let disk = storage::fake("local")?;
    disk.put("reports/q3.pdf", "quarterly report").await?;

    let _http = client::fake()
        .prevent_stray_requests()
        .with("example.com/files/logo.png*", "logo bytes");

    let bytes = bytes_of(
        Zip::create("package.zip")
            .add(folder.join("Some File.pdf"))
            .add_as(folder.join("data.xlsx"), "exports/Export.xlsx")
            .add_all([folder.join("data.xlsx")])
            .add_raw("Hello world", "hello.txt")
            .add_from_disk("local", "reports/q3.pdf")
            .add_from_disk_as("local", "reports/q3.pdf", "reports/Third quarter.pdf")
            .add_from_default_disk("reports/q3.pdf")
            .add_url("https://example.com/files/logo.png?v=2")
            .add_url_as("https://example.com/files/logo.png", "brand/Logo.png")
            .conflicts(Conflict::Rename)
            .comment("Built by laravel-zipstream"),
    )
    .await?;

    assert_eq!(
        unzip(&bytes),
        [
            file("Some File.pdf", "%PDF local file"),
            file("exports/Export.xlsx", "spreadsheet"),
            file("data.xlsx", "spreadsheet"),
            file("hello.txt", "Hello world"),
            file("q3.pdf", "quarterly report"),
            file("reports/Third quarter.pdf", "quarterly report"),
            file("q3_1.pdf", "quarterly report"),
            file("logo.png", "logo bytes"),
            file("brand/Logo.png", "logo bytes"),
        ]
    );

    let archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    assert_eq!(archive.comment(), b"Built by laravel-zipstream");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_large_file_streams_through_intact(_app: Application) -> laravel::Result<()> {
    let folder = folder("large-file");
    let contents: Vec<u8> = (0..6 * 1024 * 1024u32)
        .map(|byte| (byte % 251) as u8)
        .collect();
    std::fs::write(folder.join("video.bin"), &contents).unwrap();

    let bytes = bytes_of(Zip::create("big.zip").add(folder.join("video.bin"))).await?;
    let files = unzip(&bytes);

    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0, "video.bin");
    assert!(
        files[0].1 == contents,
        "the contents changed on the way through"
    );
    // Stored, not compressed: the zip is the file plus a few headers.
    assert!(bytes.len() > contents.len() && bytes.len() < contents.len() + 1024);

    let deflated = bytes_of(
        Zip::create("big.zip")
            .add(folder.join("video.bin"))
            .add_raw(contents.clone(), "again.bin")
            .compression(Compression::Deflate),
    )
    .await?;
    let files = unzip(&deflated);

    assert_eq!(files.len(), 2);
    assert!(files[0].1 == contents && files[1].1 == contents);
    assert!(deflated.len() < contents.len() / 10);

    Ok(())
}

#[laravel::test(app = create)]
async fn deflate_makes_text_smaller_and_reads_back(_app: Application) -> laravel::Result<()> {
    let text = "The quick brown fox jumps over the lazy dog.\n".repeat(5_000);

    let stored = bytes_of(Zip::create("a.zip").add_raw(text.clone(), "fox.txt")).await?;
    let deflated = bytes_of(
        Zip::create("a.zip")
            .add_raw(text.clone(), "fox.txt")
            .add_raw("tiny", "small.txt")
            .add_raw("", "empty.txt")
            .compression(Compression::Deflate),
    )
    .await?;

    assert!(
        deflated.len() < stored.len() / 10,
        "{} vs {}",
        deflated.len(),
        stored.len()
    );
    assert_eq!(
        unzip(&deflated),
        [
            file("fox.txt", &text),
            file("small.txt", "tiny"),
            file("empty.txt", ""),
        ]
    );

    let mut archive = zip::ZipArchive::new(Cursor::new(&deflated)).unwrap();
    let fox = archive.by_name("fox.txt").unwrap();
    assert_eq!(fox.compression(), CompressionMethod::Deflated);
    assert_eq!(fox.size(), text.len() as u64);
    assert!(fox.compressed_size() < fox.size() / 10);
    drop(fox);

    let mut archive = zip::ZipArchive::new(Cursor::new(&stored)).unwrap();
    let fox = archive.by_name("fox.txt").unwrap();
    assert_eq!(fox.compression(), CompressionMethod::Stored);
    assert_eq!(fox.compressed_size(), fox.size());

    Ok(())
}

#[laravel::test(app = create)]
async fn files_that_share_a_name_follow_the_strategy(_app: Application) -> laravel::Result<()> {
    let zip = || {
        Zip::create("a.zip")
            .add_raw("first", "report.txt")
            .add_raw("second", "Report.TXT")
    };

    assert_eq!(
        unzip(&bytes_of(zip()).await?),
        [file("report.txt", "first")]
    );
    assert_eq!(
        unzip(&bytes_of(zip().conflicts(Conflict::Replace)).await?),
        [file("Report.TXT", "second")]
    );
    assert_eq!(
        unzip(&bytes_of(zip().conflicts(Conflict::Rename)).await?),
        [file("report.txt", "first"), file("Report_1.TXT", "second")]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn names_with_other_alphabets_survive(_app: Application) -> laravel::Result<()> {
    let bytes = bytes_of(
        Zip::create("a.zip")
            .add_raw("cv", "Résumé – final.pdf")
            .add_raw("arabic", "تقرير/ملف.txt")
            .add_raw("cjk", "報告.txt"),
    )
    .await?;

    assert_eq!(
        names(&bytes),
        ["Résumé – final.pdf", "تقرير/ملف.txt", "報告.txt"]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn an_empty_zip_is_still_a_zip(_app: Application) -> laravel::Result<()> {
    let bytes = bytes_of(Zip::create("empty.zip")).await?;

    assert!(unzip(&bytes).is_empty());
    assert_eq!(bytes.len(), 22, "only the record that ends an archive");

    let bytes = bytes_of(Zip::create("empty.zip").add_raw("", "nothing.txt")).await?;

    assert_eq!(unzip(&bytes), [file("nothing.txt", "")]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_zip_holds_more_files_than_the_classic_format_counts(
    _app: Application,
) -> laravel::Result<()> {
    let mut zip = Zip::create("many.zip");

    for number in 0..70_000 {
        zip = zip.add_raw(number.to_string(), format!("files/{number}.txt"));
    }

    let zip = zip.checked().await?;
    let predicted = zip.predicted_size().expect("a size");
    let bytes = bytes_of(zip).await?;

    assert_eq!(bytes.len() as u64, predicted);

    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).expect("a valid Zip64 archive");
    assert_eq!(archive.len(), 70_000);

    for number in [0, 1, 65_534, 65_535, 65_536, 69_999] {
        let mut contents = String::new();
        archive
            .by_name(&format!("files/{number}.txt"))
            .expect("the file")
            .read_to_string(&mut contents)
            .unwrap();

        assert_eq!(contents, number.to_string());
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn many_files_with_one_name_are_numbered_quickly(_app: Application) -> laravel::Result<()> {
    let mut zip = Zip::create("many.zip").conflicts(Conflict::Rename);

    for number in 0..20_000 {
        zip = zip.add_raw(number.to_string(), "report.txt");
    }

    let names = names(&bytes_of(zip).await?);

    assert_eq!(names.len(), 20_000);
    assert_eq!(names[0], "report.txt");
    assert_eq!(names[1], "report_1.txt");
    assert_eq!(names[19_999], "report_19999.txt");

    Ok(())
}

#[laravel::test(app = create)]
async fn files_keep_their_modification_time(_app: Application) -> laravel::Result<()> {
    let folder = folder("times");
    let path = folder.join("old.txt");
    std::fs::write(&path, "written long ago").unwrap();

    // 2024-02-29 23:59:58 UTC
    let modified = UNIX_EPOCH + Duration::from_secs(1_709_251_198);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();

    let bytes = bytes_of(Zip::create("a.zip").add(&path)).await?;
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let old = archive.by_index(0).unwrap();

    let date = old.last_modified().expect("a date in the header");
    assert_eq!(
        (
            date.year(),
            date.month(),
            date.day(),
            date.hour(),
            date.minute(),
            date.second()
        ),
        (2024, 2, 29, 23, 59, 58)
    );

    let unix_times: Vec<u32> = old
        .extra_data_fields()
        .filter_map(|field| match field {
            ExtraField::ExtendedTimestamp(timestamp) => timestamp.mod_time(),
            _ => None,
        })
        .collect();
    assert_eq!(unix_times, [1_709_251_198]);

    assert_eq!(old.unix_mode(), Some(0o100_644));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_handler_returns_a_zip_as_a_download(app: Application) {
    app.get("/download")
        .await
        .assert_ok()
        .assert_download("package.zip")
        .assert_header("content-type", "application/zip")
        .assert_header_missing("content-length");
}

#[laravel::test(app = create)]
async fn a_checked_zip_announces_its_size(app: Application) -> laravel::Result<()> {
    let zip = Zip::create("package.zip")
        .add_raw("Hello world", "hello.txt")
        .add_raw("# Readme", "docs/readme.md");
    let size = bytes_of(zip).await?.len();

    app.get("/sized")
        .await
        .assert_ok()
        .assert_download("package.zip")
        .assert_header("content-type", "application/zip")
        .assert_header("content-length", &size.to_string());

    Ok(())
}

#[laravel::test(app = create)]
async fn the_predicted_size_is_the_real_size(_app: Application) -> laravel::Result<()> {
    let folder = folder("predicted");
    std::fs::write(folder.join("local.bin"), vec![7_u8; 300_000]).unwrap();

    let disk = storage::fake("local")?;
    disk.put("reports/q3.pdf", "quarterly report").await?;

    let zip = || {
        Zip::create("package.zip")
            .add(folder.join("local.bin"))
            .add_raw("Hello world", "hello.txt")
            .add_raw("", "empty.txt")
            .add_raw(
                "names in UTF-8 are longer than they look",
                "報告/Résumé.txt",
            )
            .add_from_disk("local", "reports/q3.pdf")
            .add_raw("left out, because the name is taken", "hello.txt")
    };

    for zip in [
        zip(),
        zip().comment("With a comment"),
        zip().conflicts(Conflict::Rename),
        Zip::create("empty.zip"),
    ] {
        assert_eq!(
            zip.predicted_size(),
            None,
            "nothing is known before the check"
        );

        let zip = zip.checked().await?;
        let predicted = zip.predicted_size().expect("a size");

        assert_eq!(bytes_of(zip).await?.len() as u64, predicted);
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn the_size_is_unknown_for_compressed_files_and_urls(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("example.com/*", "logo bytes");

    let deflated = Zip::create("a.zip")
        .add_raw("hello", "a.txt")
        .compression(Compression::Deflate)
        .checked()
        .await?;
    assert_eq!(deflated.predicted_size(), None);

    let with_url = Zip::create("a.zip")
        .add_raw("hello", "a.txt")
        .add_url("https://example.com/logo.png")
        .checked()
        .await?;
    assert_eq!(with_url.predicted_size(), None);
    assert_eq!(
        unzip(&bytes_of(with_url).await?),
        [file("a.txt", "hello"), file("logo.png", "logo bytes")]
    );

    // A change after the check makes the size unknown again.
    let checked = Zip::create("a.zip")
        .add_raw("hello", "a.txt")
        .checked()
        .await?;
    assert!(checked.predicted_size().is_some());
    assert_eq!(
        checked.clone().add_raw("more", "b.txt").predicted_size(),
        None
    );
    assert_eq!(checked.clone().comment("hi").predicted_size(), None);
    assert_eq!(checked.conflicts(Conflict::Rename).predicted_size(), None);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_file_that_changes_after_the_check_fails_the_download(
    app: Application,
) -> laravel::Result<()> {
    let path = folder("changed").join("report.txt");
    std::fs::write(&path, "short").unwrap();

    app.get("/changed")
        .await
        .assert_header_present("content-length")
        .assert_body_failed();

    // Without a promised size, the zip simply holds what the file holds now.
    std::fs::write(&path, "short").unwrap();
    let zip = Zip::create("changed.zip").add(&path).checked().await?;
    std::fs::write(&path, "longer than before").unwrap();

    assert_eq!(
        unzip(&bytes_of(zip).await?),
        [file("report.txt", "longer than before")]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_missing_file_cuts_an_unchecked_download_short(app: Application) {
    app.get("/missing").await.assert_body_failed();
}

#[laravel::test(app = create)]
async fn a_checked_zip_fails_before_the_download_starts(app: Application) {
    app.get("/checked").await.assert_status(500);
}

#[laravel::test(app = create)]
async fn an_unusable_name_is_an_error_even_without_a_check(app: Application) {
    let response = app.get("/unusable").await;

    response.assert_status(500);
    assert_eq!(
        response.error().expect("the error").to_string(),
        "`../..` isn't a usable name for a file in a zip."
    );
}

#[laravel::test(app = create)]
async fn checking_names_what_is_wrong(_app: Application) -> laravel::Result<()> {
    let error = Zip::create("a.zip")
        .add("/definitely/not/here.pdf")
        .checked()
        .await
        .expect_err("the file doesn't exist")
        .to_string();
    assert_eq!(
        error,
        "`/definitely/not/here.pdf` can't be added to the zip: it isn't a readable file."
    );

    let error = Zip::create("a.zip")
        .add_raw("hello", "../..")
        .checked()
        .await
        .expect_err("the name is unusable")
        .to_string();
    assert_eq!(error, "`../..` isn't a usable name for a file in a zip.");

    let error = Zip::create("a.zip")
        .add("https://example.com/logo.png?signature=secret")
        .checked()
        .await
        .expect_err("a URL isn't a local file")
        .to_string();
    assert_eq!(
        error,
        "`https://example.com/logo.png` isn't a file on this machine. Add a URL with `add_url`, and a file on a storage disk with `add_from_disk`."
    );

    let _disk = storage::fake("local")?;
    assert!(
        Zip::create("a.zip")
            .add_from_disk("local", "nope.txt")
            .checked()
            .await
            .is_err()
    );

    let folder = folder("checking");
    assert!(
        Zip::create("a.zip").add(&folder).checked().await.is_err(),
        "a folder isn't a file"
    );

    assert!(
        Zip::create("a.zip")
            .add_raw("fine", "ok.txt")
            .checked()
            .await
            .is_ok()
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_download_ends_the_stream_with_an_error(_app: Application) {
    let _http = client::fake()
        .with("example.com/gone.pdf*", 404)
        .with("unreachable.test/*", client::failed_connection());

    let error = bytes_of(
        Zip::create("a.zip")
            .add_raw("fine", "first.txt")
            .add_url("https://example.com/gone.pdf?signature=secret"),
    )
    .await
    .expect_err("the URL answers 404")
    .to_string();

    assert_eq!(
        error,
        "`gone.pdf` can't be added to the zip: https://example.com/gone.pdf answered with HTTP 404."
    );

    let error = bytes_of(
        Zip::create("a.zip").add_url_as("https://unreachable.test/a.pdf?signature=secret", "A.pdf"),
    )
    .await
    .expect_err("the URL can't be reached")
    .to_string();

    assert_eq!(
        error,
        "`A.pdf` can't be added to the zip: the download from https://unreachable.test/a.pdf failed."
    );
}

#[laravel::test(app = create)]
async fn a_zip_can_be_saved_to_a_folder(_app: Application) -> laravel::Result<()> {
    let folder = folder("save-to");

    let path = Zip::create("package.zip")
        .add_raw("Hello world", "hello.txt")
        .save_to(folder.join("exports/2026"))
        .await?;

    assert_eq!(path, folder.join("exports/2026/package.zip"));
    assert_eq!(
        unzip(&std::fs::read(&path).unwrap()),
        [file("hello.txt", "Hello world")]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_zip_can_be_saved_to_a_storage_disk(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;

    let path = Zip::create("package.zip")
        .add_raw("Hello world", "hello.txt")
        .save_to_disk("local", "/exports/")
        .await?;

    assert_eq!(path, "exports/package.zip");
    disk.assert_exists("exports/package.zip").await;
    assert_eq!(
        unzip(&disk.get("exports/package.zip").await?),
        [file("hello.txt", "Hello world")]
    );

    Ok(())
}

#[laravel::test]
async fn the_environment_sets_the_defaults_and_a_zip_can_override_them() {
    let text = "abc ".repeat(20_000);
    let app = configure()
        .with_env("ZIPSTREAM_COMPRESSION_METHOD", "deflate")
        .with_env("ZIPSTREAM_CONFLICT_STRATEGY", "rename")
        .create();

    assert_eq!(
        *app.config().section::<ZipstreamConfig>(),
        ZipstreamConfig {
            compression: Compression::Deflate,
            conflicts: Conflict::Rename,
        }
    );

    app.scope(async || {
        let zip = || {
            Zip::create("a.zip")
                .add_raw(text.clone(), "a.txt")
                .add_raw("again", "a.txt")
        };

        let from_config = bytes_of(zip()).await.unwrap();
        assert_eq!(names(&from_config), ["a.txt", "a_1.txt"]);
        assert!(from_config.len() < text.len() / 10);

        let overridden = bytes_of(
            zip()
                .compression(Compression::Store)
                .conflicts(Conflict::Skip),
        )
        .await
        .unwrap();
        assert_eq!(names(&overridden), ["a.txt"]);
        assert!(overridden.len() > text.len());
    })
    .await;
}

#[laravel::test]
async fn the_package_works_without_its_provider() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();

    app.scope(async || {
        let bytes = bytes_of(
            Zip::create("a.zip")
                .add_raw("one", "a.txt")
                .add_raw("two", "a.txt"),
        )
        .await
        .unwrap();

        assert_eq!(unzip(&bytes), [file("a.txt", "one")]);
    })
    .await;
}

#[laravel::test]
async fn an_unknown_setting_stops_the_application_from_starting() {
    let error = configure()
        .with_env("ZIPSTREAM_COMPRESSION_METHOD", "gzip")
        .try_create()
        .expect_err("the application shouldn't start")
        .to_string();

    assert!(error.contains("ZIPSTREAM_COMPRESSION_METHOD"), "{error}");
    assert!(error.contains("Use `store` or `deflate`"), "{error}");
}
