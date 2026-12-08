//! `src/Features/SupportFileDownloads/UnitTest.php`.
//!
//! PHP's action returns a file response from Storage, whose content type comes from the stored
//! file (`text/plain`); here the action returns a `Download`. `Testable` has no
//! `assert_file_downloaded`, so the tests read the `download` effect.

use laravel::Application;
use laravel::view::{View, data, view};
use laravel_livewire::prelude::*;
use laravel_livewire::{Download, Livewire, Testable};
use serde_json::{Value, json};

use crate::create;

/// "I'm the file you should download.", in base64 as the effect carries it.
const CONTENT: &str = "SSdtIHRoZSBmaWxlIHlvdSBzaG91bGQgZG93bmxvYWQu";

#[derive(Debug, Default, Component)]
pub struct FileDownloadComponent {
    pub downloaded: bool,
}

#[component(name = "conformance.downloads.file-download")]
impl FileDownloadComponent {
    #[action]
    fn no_download(&mut self) {}

    /// `Storage::disk(..)->download('download.txt', $filename, $headers)`.
    #[action]
    fn download(&mut self, filename: Option<String>, content_type: Option<String>) -> Download {
        self.downloaded = true;
        Download::new(
            filename.unwrap_or_else(|| "download.txt".to_owned()),
            "I'm the file you should download.",
        )
        .content_type(content_type.unwrap_or_else(|| "text/plain".to_owned()))
    }

    fn render(&self) -> View {
        view("livewire.conformance.downloads.thanks", data! {})
    }
}

fn download_effect<C: Component>(component: &Testable<C>) -> Value {
    component
        .effects()
        .get("download")
        .cloned()
        .unwrap_or(Value::Null)
}

#[laravel::test(app = create)]
async fn test_can_download_a_file(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component.call("download", ()).await.assert_ok();
    assert_eq!(
        download_effect(&component),
        json!({ "name": "download.txt", "content": CONTENT, "contentType": "text/plain" })
    );
}

#[laravel::test(app = create)]
async fn test_can_download_with_custom_filename(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component.call("download", "download.csv").await.assert_ok();
    let effect = download_effect(&component);
    assert_eq!(effect["name"], "download.csv");
    assert_eq!(effect["content"], CONTENT);
}

#[laravel::test(app = create)]
async fn test_can_download_with_custom_filename_and_headers(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component
        .call("download", ("download.csv", "text/csv"))
        .await
        .assert_ok();
    let effect = download_effect(&component);
    assert_eq!(effect["name"], "download.csv");
    assert_eq!(effect["content"], CONTENT);
    assert_eq!(effect["contentType"], "text/csv");
}

#[laravel::test(app = create)]
async fn test_can_download_with_custom_japanese_filename(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component
        .call("download", "ダウンロード.csv")
        .await
        .assert_ok();
    let effect = download_effect(&component);
    assert_eq!(effect["name"], "ダウンロード.csv");
    assert_eq!(effect["content"], CONTENT);
}

#[laravel::test(app = create)]
async fn test_can_download_with_custom_japanese_filename_and_headers(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component
        .call("download", ("ダウンロード.csv", "text/csv"))
        .await
        .assert_ok();
    let effect = download_effect(&component);
    assert_eq!(effect["name"], "ダウンロード.csv");
    assert_eq!(effect["content"], CONTENT);
    assert_eq!(effect["contentType"], "text/csv");
}

#[laravel::test(app = create)]
async fn test_it_refreshes_html_after_download(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component
        .call("download", ())
        .await
        .assert_ok()
        .assert_see("Thanks!");
    assert!(component.effects().contains_key("download"));
}

#[laravel::test(app = create)]
async fn test_can_assert_that_nothing_was_downloaded(app: Application) {
    let mut component = Livewire::test::<FileDownloadComponent>(&app).await;
    component.call("no_download", ()).await.assert_ok();
    assert!(!component.effects().contains_key("download"));
}
