//! Chunked uploads inside a booted application: every library's way of sending chunks, the
//! file that comes out, who may complete whose upload, the limits, and the clean-up.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use laravel::config::filesystems::{DiskConfig, LocalDisk};
use laravel::foundation::ApplicationBuilder;
use laravel::http::UploadedFile;
use laravel::http::client::Attachment;
use laravel::testing::prelude::*;
use laravel::testing::{TestRequest, TestResponse};
use laravel::{storage, task};
use laravel_chunk_upload::{
    Chunk, ChunkRequest, ChunkUploadConfig, ChunkUploadServiceProvider, Dropzone, Error, Handler,
    Position, ResumableJs, Save, clear_chunks_older_than, clear_stale_chunks, probe, receive,
    test_chunk,
};
use serde_json::Value;

// ---------------------------------------------------------------------------------------------
// The application under test
// ---------------------------------------------------------------------------------------------

/// What an upload route answers: the progress, or where the finished file went.
async fn answer(save: Save, directory: &str) -> laravel::Result<Json<Value>> {
    let Some(file) = save.file() else {
        return Ok(Json(json!({
            "finished": false,
            "done": save.percentage(),
            "handler": save.handler(),
            "chunked": save.is_chunked(),
            "first": save.chunk().is_some_and(Chunk::is_first),
            "last": save.chunk().is_some_and(Chunk::is_last),
        })));
    };

    let was_at = file.path().display().to_string();
    let inode = inode(file.path());
    let path = file.store(directory).await?;

    Ok(Json(json!({
        "finished": true,
        "done": save.percentage(),
        "handler": save.handler(),
        "chunked": save.is_chunked(),
        "assembled": file.is_assembled(),
        "path": path,
        "was_at": was_at,
        "inode": inode,
        "name": file.client_name(),
        "size": file.size(),
        "mime": file.content_type(),
        "extension": file.extension(),
        "client_extension": file.client_extension(),
        "client_mime": file.client_content_type(),
    })))
}

/// Which file on the disk this is, whatever it is called.
#[cfg(unix)]
fn inode(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;

    fs::metadata(path).ok().map(|metadata| metadata.ino())
}

#[cfg(not(unix))]
fn inode(_: &Path) -> Option<u64> {
    None
}

async fn upload(request: Request) -> laravel::Result<Json<Value>> {
    answer(receive(&request).await?, "received").await
}

async fn upload_for(request: Request) -> laravel::Result<Json<Value>> {
    let user = request.route("user").unwrap_or_default().to_owned();

    answer(receive(&request).key(user).await?, "received").await
}

async fn test_for(request: Request) -> laravel::Result<StatusCode> {
    let user = request.route("user").unwrap_or_default().to_owned();

    Ok(if probe(&request).key(user).await? {
        StatusCode::OK
    } else {
        StatusCode::NO_CONTENT
    })
}

#[laravel::input]
#[validate(anyone)]
struct VideoForm {
    #[validate(required)]
    video: UploadedFile,
    title: Option<String>,
}

async fn upload_video(request: Request) -> laravel::Result<Json<Value>> {
    let form: VideoForm = request.validate().await?;
    let save = receive(&request).file(&form.video).await?;

    let mut answer = answer(save, "videos").await?;
    answer.0["title"] = json!(form.title);

    Ok(answer)
}

#[laravel::input]
#[validate(anyone)]
struct GalleryForm {
    #[validate(required)]
    photos: Vec<UploadedFile>,
}

/// Several files in one request, each received on its own.
async fn upload_gallery(request: Request) -> laravel::Result<Json<Value>> {
    let form: GalleryForm = request.validate().await?;
    let mut stored = Vec::new();

    for photo in &form.photos {
        let save = receive(&request).file(photo).await?;

        if let Some(file) = save.file() {
            stored.push(json!({
                "name": file.client_name(),
                "path": file.store("gallery").await?,
            }));
        }
    }

    Ok(Json(json!({ "stored": stored })))
}

async fn upload_dropzone_only(request: Request) -> laravel::Result<Json<Value>> {
    answer(receive(&request).handler(Dropzone).await?, "received").await
}

async fn upload_to_archive(request: Request) -> laravel::Result<Json<Value>> {
    let save = receive(&request).await?;
    let Some(file) = save.file() else {
        return Ok(Json(
            json!({ "finished": false, "done": save.percentage() }),
        ));
    };

    let extension = file.extension().unwrap_or("bin");
    let path = file
        .store_as("/kept/", format!("upload.{extension}"))
        .disk("archive")
        .await?;
    let again = file.store("kept").disk("archive").await.is_err();

    Ok(Json(
        json!({ "finished": true, "path": path, "second_store_failed": again }),
    ))
}

async fn upload_and_move(request: Request) -> laravel::Result<Json<Value>> {
    let save = receive(&request).await?;
    let Some(file) = save.into_file() else {
        return Ok(Json(json!({ "finished": false })));
    };

    let contents = file.bytes().await?;
    let destination = {
        let config = laravel::config();
        let Some(DiskConfig::Local(archive)) = config.filesystems.disks.get("archive") else {
            panic!("the test application has an `archive` disk");
        };

        archive.root.join("moved/deep/file.bin")
    };
    file.move_to(&destination).await?;

    Ok(Json(json!({
        "finished": true,
        "read": contents.len(),
        "moved_to": destination.display().to_string(),
        "left_behind": file.path().exists(),
    })))
}

async fn upload_and_discard(request: Request) -> laravel::Result<Json<Value>> {
    let save = receive(&request).await?;
    let Some(file) = save.file() else {
        return Ok(Json(json!({ "finished": false })));
    };

    let existed = file.path().exists();
    file.delete().await?;
    file.delete().await?;

    Ok(Json(
        json!({ "finished": true, "existed": existed, "exists": file.path().exists() }),
    ))
}

/// A library of the test's own: `part`, `parts` and `upload_id`.
#[derive(Debug)]
struct Homemade;

impl Handler for Homemade {
    fn name(&self) -> &'static str {
        "homemade"
    }

    fn detect(&self, request: &ChunkRequest<'_>) -> Result<Option<Chunk>, Error> {
        let (Some(part), Some(parts), Some(id)) = (
            request.number("part")?,
            request.number("parts")?,
            request.param("upload_id"),
        ) else {
            return Ok(None);
        };
        if request.header("x-homemade").is_none() && request.file().is_some() {
            return Err(Error::InvalidChunk(
                "the `X-Homemade` header is missing".into(),
            ));
        }

        Ok(Some(Chunk::part(part, parts).identifier(id)))
    }
}

static SCRATCH: AtomicUsize = AtomicUsize::new(0);
static TIDY: std::sync::Once = std::sync::Once::new();

/// A folder of its own for one application's disks.
fn scratch() -> PathBuf {
    let all = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let ours = format!("chunk-upload-{}-", std::process::id());

    // What earlier runs left behind goes when the next run starts.
    TIDY.call_once(|| {
        for entry in fs::read_dir(all).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("chunk-upload-") && !name.starts_with(&ours) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    });

    let directory = all.join(format!("{ours}{}", SCRATCH.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();

    directory
}

fn configure_with(adjust: impl FnOnce(&mut ChunkUploadConfig) + 'static) -> ApplicationBuilder {
    let scratch = scratch();

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ChunkUploadServiceProvider);
        })
        .with_config(move |config, _| {
            config
                .filesystems
                .add_disk("work", LocalDisk::new(scratch.join("work")));
            config
                .filesystems
                .add_disk("archive", LocalDisk::new(scratch.join("archive")));
            config.filesystems.default = "work".to_owned();

            let uploads = config.section_mut::<ChunkUploadConfig>();
            uploads.disk = "work".to_owned();
            adjust(uploads);
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/", async || "home");
                route.get("/upload", test_chunk);
                route.post("/upload", upload);
                route.get("/users/{user}/upload", test_for);
                route.post("/users/{user}/upload", upload_for);
                route.post("/videos", upload_video);
                route.post("/gallery", upload_gallery);
                route.post("/dropzone", upload_dropzone_only);
                route.post("/archive", upload_to_archive);
                route.post("/move", upload_and_move);
                route.post("/discard", upload_and_discard);
            });
            routing.api(|route| {
                route.get("/upload", test_chunk);
                route.post("/upload", upload);
            });
        })
}

fn configure() -> ApplicationBuilder {
    configure_with(|_| {})
}

fn create() -> Application {
    configure().create()
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// One visitor's browser: a session cookie that travels with every request.
struct Browser<'a> {
    app: &'a Application,
    cookies: TestResponse,
}

impl<'a> Browser<'a> {
    async fn open(app: &'a Application) -> Self {
        Self {
            app,
            cookies: app.get("/").await,
        }
    }

    fn post(&self, path: &str) -> TestRequest {
        self.app.post(path).with_cookies_from(&self.cookies)
    }

    fn get(&self, path: &str) -> TestRequest {
        self.app.get(path).with_cookies_from(&self.cookies)
    }
}

/// Bytes that look like nothing in particular, the same every time.
fn bytes(length: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;

    (0..length)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

fn pieces(data: &[u8], size: usize) -> Vec<&[u8]> {
    data.chunks(size).collect()
}

fn part(bytes: &[u8], name: &str) -> Attachment {
    Attachment::from_data(bytes.to_vec(), name)
}

fn fields<const N: usize>(pairs: [(&str, String); N]) -> Vec<(String, String)> {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

/// A chunk the way Resumable.js sends it. Chunks count from 1.
fn resumable(
    request: TestRequest,
    id: &str,
    name: &str,
    number: usize,
    of: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request.attach("file", part(chunk, name)).form(fields([
        ("resumableChunkNumber", number.to_string()),
        ("resumableTotalChunks", of.to_string()),
        ("resumableIdentifier", id.to_owned()),
        ("resumableFilename", name.to_owned()),
        ("resumableTotalSize", total.to_string()),
        ("resumableCurrentChunkSize", chunk.len().to_string()),
        ("resumableType", "application/octet-stream".to_owned()),
        ("resumableRelativePath", name.to_owned()),
    ]))
}

fn resumable_query(id: &str, name: &str, number: usize, of: usize, total: usize) -> String {
    format!(
        "resumableChunkNumber={number}&resumableTotalChunks={of}&resumableIdentifier={id}&resumableFilename={name}&resumableTotalSize={total}"
    )
}

/// A chunk the way Flow.js sends it. Chunks count from 1.
fn flow(
    request: TestRequest,
    id: &str,
    name: &str,
    number: usize,
    of: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request.attach("file", part(chunk, name)).form(fields([
        ("flowChunkNumber", number.to_string()),
        ("flowTotalChunks", of.to_string()),
        ("flowIdentifier", id.to_owned()),
        ("flowFilename", name.to_owned()),
        ("flowTotalSize", total.to_string()),
        ("flowCurrentChunkSize", chunk.len().to_string()),
        ("flowRelativePath", name.to_owned()),
    ]))
}

/// A chunk the way Dropzone sends it. Chunks count from 0.
fn dropzone(
    request: TestRequest,
    uuid: &str,
    name: &str,
    index: usize,
    count: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request.attach("file", part(chunk, name)).form(fields([
        ("dzuuid", uuid.to_owned()),
        ("dzchunkindex", index.to_string()),
        ("dztotalchunkcount", count.to_string()),
        ("dztotalfilesize", total.to_string()),
        ("dzchunksize", "5".to_owned()),
        ("dzchunkbyteoffset", (index * 5).to_string()),
    ]))
}

/// A chunk the way Plupload sends it: counted from 0, and the file part is called `blob`.
fn plupload(
    request: TestRequest,
    name: &str,
    chunk_number: usize,
    chunks: usize,
    chunk: &[u8],
) -> TestRequest {
    request.attach("file", part(chunk, "blob")).form(fields([
        ("name", name.to_owned()),
        ("chunk", chunk_number.to_string()),
        ("chunks", chunks.to_string()),
    ]))
}

/// A chunk the way simple-uploader.js sends it. Chunks count from 1.
fn simple_uploader(
    request: TestRequest,
    id: &str,
    name: &str,
    number: usize,
    of: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request.attach("file", part(chunk, name)).form(fields([
        ("chunkNumber", number.to_string()),
        ("totalChunks", of.to_string()),
        ("identifier", id.to_owned()),
        ("filename", name.to_owned()),
        ("totalSize", total.to_string()),
        ("chunkSize", "5".to_owned()),
        ("currentChunkSize", chunk.len().to_string()),
        ("relativePath", name.to_owned()),
    ]))
}

/// A chunk the way ng-file-upload sends it. Chunks count from 0.
fn ng_file_upload(
    request: TestRequest,
    name: &str,
    number: usize,
    chunk_size: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request.attach("file", part(chunk, name)).form(fields([
        ("_chunkNumber", number.to_string()),
        ("_chunkSize", chunk_size.to_string()),
        ("_currentChunkSize", chunk.len().to_string()),
        ("_totalSize", total.to_string()),
    ]))
}

/// A chunk the way jQuery File Upload sends it: a byte range in a header, a file in `files[]`.
fn content_range(
    request: TestRequest,
    name: &str,
    start: usize,
    chunk: &[u8],
    total: usize,
) -> TestRequest {
    request
        .header(
            "content-range",
            format!("bytes {start}-{}/{total}", start + chunk.len() - 1),
        )
        .attach("files[]", part(chunk, name))
}

async fn root(app: &Application, disk: &'static str) -> PathBuf {
    app.scope(async || {
        let config = laravel::config();
        let Some(DiskConfig::Local(local)) = config.filesystems.disks.get(disk) else {
            panic!("`{disk}` isn't a local disk");
        };

        local.root.clone()
    })
    .await
}

fn files_under(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(directory) else {
        return files;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }

    files.sort();
    files
}

fn waiting(response: &TestResponse) -> u64 {
    response.assert_ok();
    let answer = response.json();
    assert_eq!(answer["finished"], false, "{answer}");

    answer["done"].as_u64().expect("a percentage")
}

fn finished(response: &TestResponse) -> Value {
    response.assert_ok();
    let answer = response.json();
    assert_eq!(answer["finished"], true, "{answer}");

    answer
}

/// The finished file, read back from the disk it was stored on.
async fn stored(app: &Application, disk: &'static str, answer: &Value) -> Vec<u8> {
    let path = answer["path"].as_str().expect("a stored path");

    fs::read(root(app, disk).await.join(path)).expect("the stored file")
}

fn make_older(path: &Path, by: Duration) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - by)
        .unwrap();
}

// ---------------------------------------------------------------------------------------------
// The libraries
// ---------------------------------------------------------------------------------------------

#[laravel::test(app = create)]
async fn resumable_js_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(13, 1);
    let chunks = pieces(&data, 5);

    let first = resumable(
        browser.post("/upload"),
        "13-photo",
        "photo.bin",
        1,
        3,
        chunks[0],
        13,
    )
    .await;
    assert_eq!(waiting(&first), 33);
    first
        .assert_json_path("handler", "resumable")
        .assert_json_path("chunked", true)
        .assert_json_path("first", true)
        .assert_json_path("last", false);

    let second = resumable(
        browser.post("/upload"),
        "13-photo",
        "photo.bin",
        2,
        3,
        chunks[1],
        13,
    )
    .await;
    assert_eq!(waiting(&second), 66);

    let third = resumable(
        browser.post("/upload"),
        "13-photo",
        "photo.bin",
        3,
        3,
        chunks[2],
        13,
    )
    .await;
    let answer = finished(&third);

    assert_eq!(answer["done"], 100);
    assert_eq!(answer["handler"], "resumable");
    assert_eq!(answer["name"], "photo.bin");
    assert_eq!(answer["size"], 13);
    assert_eq!(answer["assembled"], true);
    assert_eq!(answer["client_extension"], "bin");
    assert!(answer["path"].as_str().unwrap().starts_with("received/"));
    assert_eq!(stored(&app, "work", &answer).await, data);

    let leftovers = files_under(&root(&app, "work").await.join("chunks"));
    assert!(
        leftovers.is_empty(),
        "nothing waits in the chunk folder: {leftovers:?}"
    );
}

#[laravel::test(app = create)]
async fn chunks_may_arrive_in_any_order(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(23, 2);
    let chunks = pieces(&data, 5);
    assert_eq!(chunks.len(), 5);

    let mut answers = Vec::new();
    for number in [5, 2, 4, 1] {
        let response = resumable(
            browser.post("/upload"),
            "id",
            "a.bin",
            number,
            5,
            chunks[number - 1],
            23,
        )
        .await;
        answers.push(waiting(&response));
    }
    assert_eq!(answers, [20, 40, 60, 80]);

    // The file is complete when its last missing chunk arrives, whichever chunk that is.
    let last = resumable(browser.post("/upload"), "id", "a.bin", 3, 5, chunks[2], 23).await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, data);
}

#[laravel::test(app = create)]
async fn a_library_can_ask_which_chunks_have_arrived(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(12, 3);
    let chunks = pieces(&data, 5);
    let test = |number| format!("/upload?{}", resumable_query("id", "a.bin", number, 3, 12));

    browser.get(&test(1)).await.assert_status(204);

    resumable(browser.post("/upload"), "id", "a.bin", 1, 3, chunks[0], 12)
        .await
        .assert_ok();
    browser.get(&test(1)).await.assert_status(200);
    browser.get(&test(2)).await.assert_status(204);

    // Another visitor's browser asks about the same upload, and learns nothing.
    Browser::open(&app)
        .await
        .get(&test(1))
        .await
        .assert_status(204);

    resumable(browser.post("/upload"), "id", "a.bin", 2, 3, chunks[1], 12)
        .await
        .assert_ok();
    let last = resumable(browser.post("/upload"), "id", "a.bin", 3, 3, chunks[2], 12).await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, data);

    // The file is collected, so the same file is a new upload.
    browser.get(&test(1)).await.assert_status(204);
    // A request that describes no chunk at all has nothing to find.
    browser.get("/upload").await.assert_status(204);
    browser
        .get("/upload?resumableChunkNumber=9&resumableTotalChunks=3&resumableIdentifier=id")
        .await
        .assert_status(400);
}

#[laravel::test(app = create)]
async fn flow_js_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(11, 4);
    let chunks = pieces(&data, 5);
    let test = |number| {
        format!(
            "/upload?flowChunkNumber={number}&flowTotalChunks=3&flowIdentifier=11-clip&flowFilename=clip.bin&flowTotalSize=11"
        )
    };

    browser.get(&test(2)).await.assert_status(204);
    let second = flow(
        browser.post("/upload"),
        "11-clip",
        "clip.bin",
        2,
        3,
        chunks[1],
        11,
    )
    .await;
    assert_eq!(waiting(&second), 33);
    second.assert_json_path("handler", "flow");
    browser.get(&test(2)).await.assert_status(200);

    flow(
        browser.post("/upload"),
        "11-clip",
        "clip.bin",
        1,
        3,
        chunks[0],
        11,
    )
    .await
    .assert_ok();
    let last = flow(
        browser.post("/upload"),
        "11-clip",
        "clip.bin",
        3,
        3,
        chunks[2],
        11,
    )
    .await;
    let answer = finished(&last);

    assert_eq!(answer["handler"], "flow");
    assert_eq!(answer["name"], "clip.bin");
    assert_eq!(stored(&app, "work", &answer).await, data);
}

#[laravel::test(app = create)]
async fn dropzone_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(14, 5);
    let chunks = pieces(&data, 5);
    let uuid = "8c2f7b9e-1d1a-4f0e-9a51-2f0d6c4c7e11";

    let last = dropzone(
        browser.post("/upload"),
        uuid,
        "report.pdf",
        2,
        3,
        chunks[2],
        14,
    )
    .await;
    assert_eq!(waiting(&last), 33);
    last.assert_json_path("handler", "dropzone")
        .assert_json_path("last", true);

    let first = dropzone(
        browser.post("/upload"),
        uuid,
        "report.pdf",
        0,
        3,
        chunks[0],
        14,
    )
    .await;
    assert_eq!(waiting(&first), 66);

    let middle = dropzone(
        browser.post("/upload"),
        uuid,
        "report.pdf",
        1,
        3,
        chunks[1],
        14,
    )
    .await;
    let answer = finished(&middle);

    assert_eq!(answer["name"], "report.pdf");
    assert_eq!(stored(&app, "work", &answer).await, data);
}

#[laravel::test(app = create)]
async fn dropzone_may_send_a_resized_file(app: Application) {
    // Dropzone announces the size of the file the visitor chose, and can upload a smaller one.
    let browser = Browser::open(&app).await;
    let data = bytes(8, 6);
    let chunks = pieces(&data, 5);

    dropzone(
        browser.post("/upload"),
        "uuid",
        "big.jpg",
        0,
        2,
        chunks[0],
        5_000_000,
    )
    .await
    .assert_ok();
    let last = dropzone(
        browser.post("/upload"),
        "uuid",
        "big.jpg",
        1,
        2,
        chunks[1],
        5_000_000,
    )
    .await;

    assert_eq!(stored(&app, "work", &finished(&last)).await, data);
}

#[laravel::test(app = create)]
async fn plupload_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(12, 7);
    let chunks = pieces(&data, 5);

    let first = plupload(browser.post("/upload"), "My Holiday.MOV", 0, 3, chunks[0]).await;
    assert_eq!(waiting(&first), 33);
    first
        .assert_json_path("handler", "plupload")
        .assert_json_path("first", true);

    plupload(browser.post("/upload"), "My Holiday.MOV", 1, 3, chunks[1])
        .await
        .assert_ok();
    let last = plupload(browser.post("/upload"), "My Holiday.MOV", 2, 3, chunks[2]).await;
    let answer = finished(&last);

    // Plupload uploads every chunk as `blob`, and says the file's name on the side.
    assert_eq!(answer["name"], "My Holiday.MOV");
    assert_eq!(answer["client_extension"], "MOV");
    assert_eq!(stored(&app, "work", &answer).await, data);
}

#[laravel::test(app = create)]
async fn plupload_sends_a_small_file_as_one_chunk(app: Application) {
    let browser = Browser::open(&app).await;

    let only = plupload(browser.post("/upload"), "note.txt", 0, 1, b"hello").await;
    let answer = finished(&only);
    assert_eq!(answer["handler"], "plupload");
    assert_eq!(stored(&app, "work", &answer).await, b"hello");

    // An empty file is chunk 0 of 0.
    let empty = plupload(browser.post("/upload"), "empty.txt", 0, 0, b"").await;
    let answer = finished(&empty);
    assert_eq!(answer["size"], 0);
    assert_eq!(stored(&app, "work", &answer).await, b"");
}

#[laravel::test(app = create)]
async fn simple_uploader_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(15, 8);
    let chunks = pieces(&data, 5);
    let test = |number| {
        format!(
            "/upload?chunkNumber={number}&totalChunks=3&identifier=abc&filename=song.mp3&totalSize=15"
        )
    };

    browser.get(&test(3)).await.assert_status(204);
    let third = simple_uploader(
        browser.post("/upload"),
        "abc",
        "song.mp3",
        3,
        3,
        chunks[2],
        15,
    )
    .await;
    assert_eq!(waiting(&third), 33);
    third.assert_json_path("handler", "simple-uploader");
    browser.get(&test(3)).await.assert_status(200);

    simple_uploader(
        browser.post("/upload"),
        "abc",
        "song.mp3",
        1,
        3,
        chunks[0],
        15,
    )
    .await
    .assert_ok();
    let last = simple_uploader(
        browser.post("/upload"),
        "abc",
        "song.mp3",
        2,
        3,
        chunks[1],
        15,
    )
    .await;

    assert_eq!(stored(&app, "work", &finished(&last)).await, data);
}

#[laravel::test(app = create)]
async fn ng_file_upload_chunks_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(13, 9);
    let chunks = pieces(&data, 5);

    let first = ng_file_upload(browser.post("/upload"), "scan.tiff", 0, 5, chunks[0], 13).await;
    assert_eq!(waiting(&first), 33);
    first.assert_json_path("handler", "ng-file-upload");

    ng_file_upload(browser.post("/upload"), "scan.tiff", 1, 5, chunks[1], 13)
        .await
        .assert_ok();
    let last = ng_file_upload(browser.post("/upload"), "scan.tiff", 2, 5, chunks[2], 13).await;
    let answer = finished(&last);

    assert_eq!(answer["name"], "scan.tiff");
    assert_eq!(stored(&app, "work", &answer).await, data);

    // A current chunk larger than the chunk size can't be true.
    ng_file_upload(browser.post("/upload"), "scan.tiff", 0, 2, chunks[0], 13)
        .await
        .assert_status(400);
}

#[laravel::test(app = create)]
async fn jquery_file_upload_byte_ranges_become_the_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(12, 10);
    let chunks = pieces(&data, 5);

    let first = content_range(browser.post("/upload"), "disk.iso", 0, chunks[0], 12).await;
    assert_eq!(waiting(&first), 41);
    first
        .assert_json_path("handler", "content-range")
        .assert_json_path("first", true)
        .assert_json_path("last", false);

    let second = content_range(browser.post("/upload"), "disk.iso", 5, chunks[1], 12).await;
    assert_eq!(waiting(&second), 83);

    let last = content_range(browser.post("/upload"), "disk.iso", 10, chunks[2], 12).await;
    let answer = finished(&last);

    assert_eq!(answer["name"], "disk.iso");
    assert_eq!(answer["size"], 12);
    assert_eq!(stored(&app, "work", &answer).await, data);
    assert!(files_under(&root(&app, "work").await.join("chunks")).is_empty());
}

#[laravel::test(app = create)]
async fn byte_ranges_have_to_arrive_in_order(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(15, 11);
    let chunks = pieces(&data, 5);

    content_range(browser.post("/upload"), "a.bin", 0, chunks[0], 15)
        .await
        .assert_ok();

    // The third range before the second: the library is told to go back.
    content_range(browser.post("/upload"), "a.bin", 10, chunks[2], 15)
        .await
        .assert_status(409);

    // A range that isn't the size it says.
    browser
        .post("/upload")
        .header("content-range", "bytes 5-9/15")
        .attach("files[]", part(b"1234", "a.bin"))
        .await
        .assert_status(400);
    // A range past the end of the file.
    browser
        .post("/upload")
        .header("content-range", "bytes 13-17/15")
        .attach("files[]", part(b"12345", "a.bin"))
        .await
        .assert_status(400);

    // Starting over is allowed, and the second attempt is the one that counts.
    let again = bytes(15, 12);
    let chunks = pieces(&again, 5);
    content_range(browser.post("/upload"), "a.bin", 0, chunks[0], 15)
        .await
        .assert_ok();
    content_range(browser.post("/upload"), "a.bin", 5, chunks[1], 15)
        .await
        .assert_ok();
    let last = content_range(browser.post("/upload"), "a.bin", 10, chunks[2], 15).await;

    assert_eq!(stored(&app, "work", &finished(&last)).await, again);
}

#[laravel::test(app = create)]
async fn a_file_sent_in_one_request_is_complete_at_once(app: Application) {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR and the rest";

    let response = app
        .post("/upload")
        .attach("file", part(png, "logo.png"))
        .await;
    let answer = finished(&response);

    assert_eq!(answer["handler"], "single");
    assert_eq!(answer["chunked"], false);
    assert_eq!(answer["assembled"], false);
    assert_eq!(answer["name"], "logo.png");
    assert_eq!(answer["mime"], "image/png");
    assert_eq!(answer["extension"], "png");
    assert!(answer["path"].as_str().unwrap().ends_with(".png"));
    assert_eq!(stored(&app, "work", &answer).await, png);

    // `files[]` and a lone `files` are found too.
    let listed = app
        .post("/upload")
        .attach("files[]", part(b"one", "one.txt"))
        .await;
    assert_eq!(stored(&app, "work", &finished(&listed)).await, b"one");
    let lone = app
        .post("/upload")
        .attach("files", part(b"two", "two.txt"))
        .await;
    assert_eq!(stored(&app, "work", &finished(&lone)).await, b"two");
}

#[laravel::test(app = create)]
async fn the_kind_of_an_assembled_file_is_read_from_its_bytes(app: Application) {
    let browser = Browser::open(&app).await;
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.extend(bytes(40, 13));
    let chunks = pieces(&pdf, 20);

    for (index, chunk) in chunks.iter().enumerate() {
        // The visitor calls it a picture. Its bytes say otherwise.
        let response = dropzone(
            browser.post("/upload"),
            "uuid",
            "holiday.jpg",
            index,
            chunks.len(),
            chunk,
            pdf.len(),
        )
        .await;

        if index + 1 == chunks.len() {
            let answer = finished(&response);
            assert_eq!(answer["mime"], "application/pdf");
            assert_eq!(answer["extension"], "pdf");
            assert_eq!(answer["client_extension"], "jpg");
            assert!(answer["path"].as_str().unwrap().ends_with(".pdf"));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What a request may and may not do
// ---------------------------------------------------------------------------------------------

#[laravel::test(app = create)]
async fn a_request_without_a_file_is_refused(app: Application) {
    app.post("/upload").await.assert_status(400);
    app.post("/upload")
        .form([("file", "not a file")])
        .await
        .assert_status(400);
    app.post("/upload")
        .form([
            ("resumableChunkNumber", "1"),
            ("resumableTotalChunks", "3"),
            ("resumableIdentifier", "id"),
        ])
        .await
        .assert_status(400);
}

#[laravel::test(app = create)]
async fn chunk_numbers_that_cannot_be_true_are_refused(app: Application) {
    let browser = Browser::open(&app).await;

    for (number, of) in [
        ("0", "3"),
        ("4", "3"),
        ("1", "0"),
        ("x", "3"),
        ("1", "-3"),
        ("1.5", "3"),
        ("99999999999999999999999", "3"),
    ] {
        browser
            .post("/upload")
            .attach("file", part(b"12345", "a.bin"))
            .form([
                ("resumableChunkNumber", number),
                ("resumableTotalChunks", of),
                ("resumableIdentifier", "id"),
            ])
            .await
            .assert_status(400);
    }

    assert!(files_under(&root(&app, "work").await.join("chunks")).is_empty());
}

#[laravel::test(app = create)]
async fn nothing_the_browser_sends_becomes_a_path(app: Application) {
    let browser = Browser::open(&app).await;
    let work = root(&app, "work").await;
    let outside = work.parent().unwrap().join("escaped.part");

    let response = browser
        .post("/upload")
        .attach("file", part(b"12345", "../../../escaped.part"))
        .form([
            ("resumableChunkNumber", "1"),
            ("resumableTotalChunks", "2"),
            ("resumableIdentifier", "../../../escaped"),
            ("resumableFilename", "../../../escaped.part"),
        ])
        .await;
    assert_eq!(waiting(&response), 50);

    assert!(!outside.exists());
    let kept = files_under(&work);
    assert_eq!(kept.len(), 1, "{kept:?}");
    let relative = kept[0]
        .strip_prefix(&work)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let names: Vec<_> = relative.split('/').collect();
    assert_eq!(names.len(), 4, "{relative}");
    assert_eq!(names[0], "chunks");
    assert_eq!(names[1].len(), 2);
    assert_eq!(names[2].len(), 64);
    assert!(names[2].bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(names[3], "1.part");

    let last = browser
        .post("/upload")
        .attach("file", part(b"67890", "../../../escaped.part"))
        .form([
            ("resumableChunkNumber", "2"),
            ("resumableTotalChunks", "2"),
            ("resumableIdentifier", "../../../escaped"),
            ("resumableFilename", "../../../escaped.part"),
        ])
        .await;
    let answer = finished(&last);

    // The name the application is told is a name, never a path.
    assert_eq!(answer["name"], "escaped.part");
    assert!(!outside.exists());
    assert_eq!(stored(&app, "work", &answer).await, b"1234567890");
}

#[laravel::test(app = create)]
async fn one_visitor_cannot_complete_another_visitors_upload(app: Application) {
    let alice = Browser::open(&app).await;
    let mallory = Browser::open(&app).await;

    let hers = resumable(alice.post("/upload"), "id", "a.bin", 1, 2, b"alice", 10).await;
    assert_eq!(waiting(&hers), 50);

    // The same upload, by its name, its identifier and its size, from another session.
    let theirs = resumable(mallory.post("/upload"), "id", "a.bin", 2, 2, b"EVIL!", 10).await;
    assert_eq!(waiting(&theirs), 50, "the two halves don't meet");

    let last = resumable(alice.post("/upload"), "id", "a.bin", 2, 2, b"-okay", 10).await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, b"alice-okay");
}

#[laravel::test(app = create)]
async fn a_key_keeps_uploads_apart(app: Application) {
    let browser = Browser::open(&app).await;
    let test = |user: u32, number| {
        format!(
            "/users/{user}/upload?{}",
            resumable_query("id", "a.bin", number, 2, 10)
        )
    };

    let first = resumable(
        browser.post("/users/7/upload"),
        "id",
        "a.bin",
        1,
        2,
        b"seven",
        10,
    )
    .await;
    assert_eq!(waiting(&first), 50);

    browser.get(&test(7, 1)).await.assert_status(200);
    browser.get(&test(8, 1)).await.assert_status(204);
    // Without the key, the chunk isn't found either.
    browser
        .get(&format!(
            "/upload?{}",
            resumable_query("id", "a.bin", 1, 2, 10)
        ))
        .await
        .assert_status(204);

    let other = resumable(
        browser.post("/users/8/upload"),
        "id",
        "a.bin",
        2,
        2,
        b"eight",
        10,
    )
    .await;
    assert_eq!(waiting(&other), 50);

    let last = resumable(
        browser.post("/users/7/upload"),
        "id",
        "a.bin",
        2,
        2,
        b"-done",
        10,
    )
    .await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, b"seven-done");
}

#[laravel::test(app = create)]
async fn a_route_without_a_session_tells_visitors_apart_by_address_and_browser(app: Application) {
    let chrome = |request: TestRequest| {
        request
            .with_ip([203, 0, 113, 7])
            .header("user-agent", "Chrome")
    };

    let first = resumable(
        chrome(app.post("/api/upload")),
        "id",
        "a.bin",
        1,
        2,
        b"12345",
        10,
    )
    .await;
    assert_eq!(waiting(&first), 50);

    let test = format!("/api/upload?{}", resumable_query("id", "a.bin", 1, 2, 10));
    chrome(app.get(&test)).await.assert_status(200);
    // Another browser at the same address, and the same browser at another address.
    app.get(&test)
        .with_ip([203, 0, 113, 7])
        .header("user-agent", "Firefox")
        .await
        .assert_status(204);
    app.get(&test)
        .with_ip([203, 0, 113, 8])
        .header("user-agent", "Chrome")
        .await
        .assert_status(204);

    let last = resumable(
        chrome(app.post("/api/upload")),
        "id",
        "a.bin",
        2,
        2,
        b"67890",
        10,
    )
    .await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, b"1234567890");
}

fn create_naming_by_browser() -> Application {
    configure()
        .with_envs([
            ("CHUNK_UPLOAD_USE_SESSION", "false"),
            ("CHUNK_UPLOAD_USE_BROWSER", "true"),
        ])
        .create()
}

#[laravel::test(app = create_naming_by_browser)]
async fn naming_by_browser_needs_no_cookies(app: Application) {
    // Every request starts a session of its own, as a client that keeps no cookies does.
    let first = resumable(app.post("/upload"), "id", "a.bin", 1, 2, b"12345", 10).await;
    assert_eq!(waiting(&first), 50);

    let last = resumable(app.post("/upload"), "id", "a.bin", 2, 2, b"67890", 10).await;
    assert_eq!(stored(&app, "work", &finished(&last)).await, b"1234567890");
}

#[laravel::test(app = create)]
async fn without_cookies_the_session_keeps_every_request_apart(app: Application) {
    let first = resumable(app.post("/upload"), "id", "a.bin", 1, 2, b"12345", 10).await;
    assert_eq!(waiting(&first), 50);

    let second = resumable(app.post("/upload"), "id", "a.bin", 2, 2, b"67890", 10).await;
    assert_eq!(
        waiting(&second),
        50,
        "a new session each time, so the chunks never meet"
    );
}

// ---------------------------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------------------------

fn create_with_small_limits() -> Application {
    configure_with(|uploads| {
        uploads.max_file_size = Some(12);
        uploads.max_chunks = 4;
    })
    .create()
}

#[laravel::test(app = create_with_small_limits)]
async fn a_file_announced_over_the_limit_is_refused_before_anything_is_kept(app: Application) {
    let browser = Browser::open(&app).await;

    resumable(browser.post("/upload"), "id", "a.bin", 1, 3, b"12345", 13)
        .await
        .assert_status(413);
    content_range(browser.post("/upload"), "a.bin", 0, b"12345", 13)
        .await
        .assert_status(413);
    // A whole file over the limit, too.
    browser
        .post("/upload")
        .attach("file", part(&bytes(13, 14), "a.bin"))
        .await
        .assert_status(413);

    assert!(files_under(&root(&app, "work").await.join("chunks")).is_empty());

    // Exactly the limit is fine.
    browser
        .post("/upload")
        .attach("file", part(&bytes(12, 14), "a.bin"))
        .await
        .assert_ok();
}

#[laravel::test(app = create_with_small_limits)]
async fn a_file_that_grows_over_the_limit_is_thrown_away(app: Application) {
    // Plupload never says how large the file is.
    let browser = Browser::open(&app).await;

    plupload(browser.post("/upload"), "a.bin", 0, 4, b"12345")
        .await
        .assert_ok();
    plupload(browser.post("/upload"), "a.bin", 1, 4, b"12345")
        .await
        .assert_ok();
    plupload(browser.post("/upload"), "a.bin", 2, 4, b"12345")
        .await
        .assert_status(413);

    assert!(files_under(&root(&app, "work").await.join("chunks")).is_empty());
}

#[laravel::test(app = create_with_small_limits)]
async fn an_upload_in_too_many_chunks_is_refused(app: Application) {
    let browser = Browser::open(&app).await;

    resumable(browser.post("/upload"), "id", "a.bin", 1, 5, b"1", 5)
        .await
        .assert_status(413);
    dropzone(browser.post("/upload"), "uuid", "a.bin", 0, 5, b"1", 5)
        .await
        .assert_status(413);
    resumable(browser.post("/upload"), "id", "a.bin", 1, 4, b"1", 4)
        .await
        .assert_ok();
}

#[laravel::test(app = create)]
async fn chunks_that_do_not_add_up_to_the_announced_size_are_refused(app: Application) {
    let browser = Browser::open(&app).await;

    resumable(browser.post("/upload"), "id", "a.bin", 1, 2, b"12345", 12)
        .await
        .assert_ok();
    resumable(browser.post("/upload"), "id", "a.bin", 2, 2, b"67890", 12)
        .await
        .assert_status(400);

    assert!(
        files_under(&root(&app, "work").await.join("chunks")).is_empty(),
        "the upload starts over"
    );
}

// ---------------------------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------------------------

fn create_with_a_handler_of_its_own() -> Application {
    configure_with(|uploads| {
        uploads.handler(Homemade);
    })
    .create()
}

#[laravel::test(app = create_with_a_handler_of_its_own)]
async fn an_application_can_add_a_handler(app: Application) {
    let browser = Browser::open(&app).await;
    let homemade = |number: usize, chunk: &[u8]| {
        browser
            .post("/upload")
            .header("x-homemade", "yes")
            .attach("file", part(chunk, "a.bin"))
            .form(fields([
                ("part", number.to_string()),
                ("parts", "2".to_owned()),
                ("upload_id", "mine".to_owned()),
            ]))
    };

    let first = homemade(1, b"12345").await;
    assert_eq!(waiting(&first), 50);
    first.assert_json_path("handler", "homemade");
    browser
        .get("/upload?part=1&parts=2&upload_id=mine")
        .await
        .assert_status(200);

    let last = homemade(2, b"67890").await;
    let answer = finished(&last);
    assert_eq!(answer["handler"], "homemade");
    assert_eq!(stored(&app, "work", &answer).await, b"1234567890");

    // The handler's own refusal reaches the browser.
    browser
        .post("/upload")
        .attach("file", part(b"12345", "a.bin"))
        .form([("part", "1"), ("parts", "2"), ("upload_id", "mine")])
        .await
        .assert_status(400);

    // The built-in handlers still answer.
    let other = resumable(browser.post("/upload"), "id", "a.bin", 1, 2, b"12345", 10).await;
    other.assert_json_path("handler", "resumable");
}

fn create_with_only_resumable() -> Application {
    configure_with(|uploads| {
        uploads.clear_handlers().handler(ResumableJs);
    })
    .create()
}

#[laravel::test(app = create_with_only_resumable)]
async fn an_application_can_choose_its_handlers(app: Application) {
    let browser = Browser::open(&app).await;

    let known = resumable(browser.post("/upload"), "id", "a.bin", 1, 2, b"12345", 10).await;
    assert_eq!(waiting(&known), 50);

    // Dropzone isn't asked, so its chunk is taken for a whole file.
    let unknown = dropzone(browser.post("/upload"), "uuid", "b.bin", 0, 2, b"12345", 10).await;
    let answer = finished(&unknown);
    assert_eq!(answer["handler"], "single");
    assert_eq!(stored(&app, "work", &answer).await, b"12345");
}

#[laravel::test(app = create)]
async fn a_route_can_name_its_handler(app: Application) {
    let browser = Browser::open(&app).await;

    let chunk = dropzone(
        browser.post("/dropzone"),
        "uuid",
        "a.bin",
        0,
        2,
        b"12345",
        10,
    )
    .await;
    assert_eq!(waiting(&chunk), 50);
    chunk.assert_json_path("handler", "dropzone");

    // Resumable.js isn't asked on this route.
    let other = resumable(browser.post("/dropzone"), "id", "b.bin", 1, 2, b"12345", 10).await;
    assert_eq!(finished(&other)["handler"], "single");
}

#[laravel::test(app = create)]
async fn a_form_can_name_its_file_field(app: Application) {
    let browser = Browser::open(&app).await;
    let send = |index: usize, chunk: &[u8]| {
        browser
            .post("/videos")
            .attach("video", part(chunk, "clip.mov"))
            .form(fields([
                ("title", "  Summer  ".to_owned()),
                ("dzuuid", "uuid".to_owned()),
                ("dzchunkindex", index.to_string()),
                ("dztotalchunkcount", "2".to_owned()),
            ]))
    };

    assert_eq!(waiting(&send(0, b"12345").await), 50);

    let last = send(1, b"67890").await;
    let answer = finished(&last);
    assert_eq!(answer["title"], "Summer");
    assert!(answer["path"].as_str().unwrap().starts_with("videos/"));
    assert_eq!(stored(&app, "work", &answer).await, b"1234567890");

    // The form's own rules still apply.
    browser
        .post("/videos")
        .header("accept", "application/json")
        .form([("title", "No file")])
        .await
        .assert_status(422);
}

#[laravel::test(app = create)]
async fn several_files_in_one_request_are_received_one_by_one(app: Application) {
    let response = app
        .post("/gallery")
        .attach("photos[]", part(b"first photo", "one.jpg"))
        .attach("photos[]", part(b"second", "two.jpg"))
        .attach("photos[]", part(b"3", "three.jpg"))
        .await;
    response.assert_ok();

    let answer = response.json();
    let stored = answer["stored"].as_array().unwrap();
    let names: Vec<_> = stored
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["one.jpg", "two.jpg", "three.jpg"]);

    let work = root(&app, "work").await;
    let contents: Vec<_> = stored
        .iter()
        .map(|file| fs::read(work.join(file["path"].as_str().unwrap())).unwrap())
        .collect();
    assert_eq!(
        contents,
        [b"first photo".to_vec(), b"second".to_vec(), b"3".to_vec()]
    );
}

// ---------------------------------------------------------------------------------------------
// The finished file
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
#[laravel::test(app = create)]
async fn storing_on_the_chunk_disk_renames_the_file(app: Application) {
    use std::os::unix::fs::MetadataExt;

    let browser = Browser::open(&app).await;
    let work = root(&app, "work").await;

    dropzone(browser.post("/upload"), "uuid", "a.bin", 0, 2, b"12345", 10)
        .await
        .assert_ok();
    let chunk = files_under(&work.join("chunks"))
        .pop()
        .expect("the first chunk");
    assert!(chunk.ends_with("1.part"));

    let last = dropzone(browser.post("/upload"), "uuid", "a.bin", 1, 2, b"67890", 10).await;
    let answer = finished(&last);

    let was_at = Path::new(answer["was_at"].as_str().unwrap());
    assert!(was_at.is_absolute());
    assert!(was_at.starts_with(work.join("chunks")), "{was_at:?}");
    assert!(!was_at.exists(), "the file has left the chunk folder");

    let now_at = work.join(answer["path"].as_str().unwrap());
    assert_eq!(fs::read(&now_at).unwrap(), b"1234567890");
    // The same file under a new name, not a copy of it.
    assert_eq!(
        Some(fs::metadata(&now_at).unwrap().ino()),
        answer["inode"].as_u64()
    );
}

#[laravel::test(app = create)]
async fn the_file_can_go_to_another_disk_under_a_name(app: Application) {
    let browser = Browser::open(&app).await;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(bytes(22, 15));
    let chunks = pieces(&png, 10);

    for (index, chunk) in chunks.iter().enumerate() {
        let response = dropzone(
            browser.post("/archive"),
            "uuid",
            "a.png",
            index,
            3,
            chunk,
            30,
        )
        .await;
        response.assert_ok();

        if index == 2 {
            let answer = response.json();
            assert_eq!(answer["finished"], true);
            assert_eq!(answer["path"], "kept/upload.png");
            assert_eq!(
                answer["second_store_failed"], true,
                "the file has moved, and can't move twice"
            );
            assert_eq!(stored(&app, "archive", &answer).await, png);
        }
    }

    assert!(
        files_under(&root(&app, "work").await).is_empty(),
        "nothing stays on the chunk disk"
    );
}

#[laravel::test(app = create)]
async fn a_faked_disk_receives_the_finished_file(app: Application) {
    // What an application's own tests do: fake the disk the handler stores on.
    let archive = storage::fake("archive").unwrap();
    let browser = Browser::open(&app).await;

    dropzone(
        browser.post("/archive"),
        "uuid",
        "a.bin",
        0,
        2,
        b"12345",
        10,
    )
    .await
    .assert_ok();
    archive.assert_missing("kept/upload.bin").await;
    dropzone(
        browser.post("/archive"),
        "uuid",
        "a.bin",
        1,
        2,
        b"67890",
        10,
    )
    .await
    .assert_ok()
    .assert_json_path("path", "kept/upload.bin");

    archive
        .assert_contents("kept/upload.bin", b"1234567890")
        .await;
    assert!(
        files_under(&root(&app, "archive").await).is_empty(),
        "the real disk was never touched"
    );
}

#[laravel::test(app = create)]
async fn the_chunk_disk_itself_can_be_faked(app: Application) {
    let work = storage::fake("work").unwrap();
    let browser = Browser::open(&app).await;

    resumable(browser.post("/upload"), "id", "a.bin", 1, 2, b"12345", 10)
        .await
        .assert_ok();
    let last = resumable(browser.post("/upload"), "id", "a.bin", 2, 2, b"67890", 10).await;
    let answer = finished(&last);

    work.assert_contents(answer["path"].as_str().unwrap(), b"1234567890")
        .await;
    assert!(
        files_under(&root(&app, "work").await).is_empty(),
        "the chunks are gone"
    );
}

#[laravel::test(app = create)]
async fn the_file_can_be_read_and_moved_anywhere(app: Application) {
    let browser = Browser::open(&app).await;

    dropzone(browser.post("/move"), "uuid", "a.bin", 0, 2, b"12345", 10)
        .await
        .assert_ok();
    let last = dropzone(browser.post("/move"), "uuid", "a.bin", 1, 2, b"67890", 10).await;
    last.assert_ok();
    let answer = last.json();

    assert_eq!(answer["read"], 10);
    assert_eq!(answer["left_behind"], false);
    let moved_to = PathBuf::from(answer["moved_to"].as_str().unwrap());
    assert_eq!(fs::read(&moved_to).unwrap(), b"1234567890");

    assert!(moved_to.starts_with(root(&app, "archive").await));

    // A whole file is Laravel's temporary file, which is copied.
    let whole = browser
        .post("/move")
        .attach("file", part(b"whole", "b.bin"))
        .await;
    whole.assert_ok();
    assert_eq!(fs::read(&moved_to).unwrap(), b"whole");
}

#[laravel::test(app = create)]
async fn the_file_can_be_thrown_away(app: Application) {
    let browser = Browser::open(&app).await;

    dropzone(
        browser.post("/discard"),
        "uuid",
        "a.bin",
        0,
        2,
        b"12345",
        10,
    )
    .await
    .assert_ok();
    let last = dropzone(
        browser.post("/discard"),
        "uuid",
        "a.bin",
        1,
        2,
        b"67890",
        10,
    )
    .await;

    last.assert_ok()
        .assert_json_path("existed", true)
        .assert_json_path("exists", false);
    assert!(files_under(&root(&app, "work").await).is_empty());

    browser
        .post("/discard")
        .attach("file", part(b"whole", "b.bin"))
        .await
        .assert_ok()
        .assert_json_path("finished", true);
}

#[laravel::test(app = create)]
async fn a_larger_file_arrives_intact_whatever_the_order(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(3 * 1024 * 1024 + 4321, 16);
    let chunks = pieces(&data, 256 * 1024);
    let count = chunks.len();
    assert_eq!(count, 13);

    // Even chunks first, back to front, then the odd ones.
    let order: Vec<usize> = (0..count)
        .rev()
        .filter(|index| index % 2 == 0)
        .chain((0..count).filter(|index| index % 2 == 1))
        .collect();

    let mut answer = None;
    for index in order {
        let response = dropzone(
            browser.post("/upload"),
            "big",
            "big.bin",
            index,
            count,
            chunks[index],
            data.len(),
        )
        .await;
        response.assert_ok();
        if response.json()["finished"] == true {
            answer = Some(response.json());
        }
    }

    let answer = answer.expect("the last request finishes the file");
    assert_eq!(answer["size"], data.len());
    assert!(
        stored(&app, "work", &answer).await == data,
        "the file is byte for byte the one sent"
    );
}

#[laravel::test(app = create)]
async fn chunks_sent_at_the_same_time_make_one_file(app: Application) {
    let browser = Browser::open(&app).await;
    let data = bytes(4 * 64 * 1024, 17);
    let chunks = pieces(&data, 64 * 1024);
    let send = |index: usize| {
        dropzone(
            browser.post("/upload"),
            "together",
            "t.bin",
            index,
            4,
            chunks[index],
            data.len(),
        )
    };

    for _ in 0..5 {
        let (a, b, c, d) = task::join!(send(0), send(1), send(2), send(3));
        let responses = [a, b, c, d];

        let done: Vec<Value> = responses
            .iter()
            .map(|response| {
                response.assert_ok();
                response.json()
            })
            .filter(|answer| answer["finished"] == true)
            .collect();

        assert_eq!(done.len(), 1, "exactly one request puts the file together");
        assert!(stored(&app, "work", &done[0]).await == data);
        assert!(files_under(&root(&app, "work").await.join("chunks")).is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// Clean-up
// ---------------------------------------------------------------------------------------------

#[laravel::test(app = create)]
async fn the_command_clears_uploads_nobody_finished(app: Application) {
    let browser = Browser::open(&app).await;
    let chunks = root(&app, "work").await.join("chunks");

    app.command("uploads:clear")
        .await
        .assert_successful()
        .assert_error_output_contains("Chunks: no old files");

    // An upload abandoned four hours ago, and one that is under way.
    resumable(
        browser.post("/upload"),
        "old",
        "old.bin",
        1,
        3,
        b"12345",
        15,
    )
    .await
    .assert_ok();
    resumable(
        browser.post("/upload"),
        "old",
        "old.bin",
        2,
        3,
        b"12345",
        15,
    )
    .await
    .assert_ok();
    for file in files_under(&chunks) {
        make_older(&file, Duration::from_secs(4 * 3600));
    }
    resumable(
        browser.post("/upload"),
        "new",
        "new.bin",
        1,
        3,
        b"12345",
        15,
    )
    .await
    .assert_ok();
    assert_eq!(files_under(&chunks).len(), 3);

    let quiet = app.command("uploads:clear --older-than=300").await;
    quiet
        .assert_successful()
        .assert_error_output_contains("Chunks: no old files");
    assert_eq!(
        quiet.output(),
        "",
        "nothing is listed unless something is deleted"
    );

    let cleared = app.command("uploads:clear -v").await;
    cleared
        .assert_successful()
        .assert_error_output_contains("Found 2 files in ")
        .assert_error_output_contains("Chunks: cleared 2 files (10 B)");
    // The deleted files, one a line, and nothing else, so the list can be piped.
    let listed: Vec<_> = cleared.output().lines().map(str::to_owned).collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(
        listed[0].ends_with("/1.part") && listed[1].ends_with("/2.part"),
        "{listed:?}"
    );
    assert!(
        listed.iter().all(|line| !line.starts_with('/')),
        "{listed:?}"
    );

    let kept = files_under(&chunks);
    assert_eq!(kept.len(), 1, "{kept:?}");

    // The upload under way carries on.
    resumable(
        browser.post("/upload"),
        "new",
        "new.bin",
        2,
        3,
        b"67890",
        15,
    )
    .await
    .assert_ok();
    let last = resumable(
        browser.post("/upload"),
        "new",
        "new.bin",
        3,
        3,
        b"abcde",
        15,
    )
    .await;
    assert_eq!(
        stored(&app, "work", &finished(&last)).await,
        b"1234567890abcde"
    );

    app.command("uploads:clear")
        .await
        .assert_error_output_contains("Chunks: no old files");
}

#[laravel::test(app = create)]
async fn the_command_can_be_told_how_old_is_old(app: Application) {
    let browser = Browser::open(&app).await;
    let chunks = root(&app, "work").await.join("chunks");

    resumable(browser.post("/upload"), "id", "a.bin", 1, 3, b"12345", 15)
        .await
        .assert_ok();
    for file in files_under(&chunks) {
        make_older(&file, Duration::from_secs(20 * 60));
    }

    app.command("uploads:clear --older-than=30")
        .await
        .assert_error_output_contains("Chunks: no old files");

    let cleared = app.command("uploads:clear --older-than=10").await;
    cleared
        .assert_successful()
        .assert_error_output_contains("Chunks: cleared 1 file (5 B)");
    assert_eq!(cleared.output(), "", "the files are listed only with -v");

    assert!(!chunks.exists() || files_under(&chunks).is_empty());
}

#[laravel::test(app = create)]
async fn a_finished_file_nobody_collected_is_cleared_too(app: Application) {
    let chunks = root(&app, "work").await.join("chunks");

    let cleared = app
        .scope(async || {
            // What a handler that neither stores nor moves the file leaves behind.
            let shard = chunks.join("ab");
            fs::create_dir_all(&shard).unwrap();
            let left = shard.join(format!("{}.token.part", "ab".repeat(32)));
            fs::write(&left, b"forgotten").unwrap();
            make_older(&left, Duration::from_secs(4 * 3600));

            let nothing = clear_chunks_older_than(Duration::from_secs(5 * 3600))
                .await
                .unwrap();
            assert!(nothing.deleted.is_empty());

            clear_stale_chunks().await.unwrap()
        })
        .await;

    assert_eq!(cleared.deleted.len(), 1);
    assert_eq!(cleared.bytes, 9);
    assert!(cleared.failed.is_empty());
    assert!(!chunks.join("ab").exists(), "the emptied folder goes too");
}

#[laravel::test(app = create)]
async fn the_scheduler_clears_old_chunks_every_hour(app: Application) {
    app.command("schedule:list")
        .await
        .assert_successful()
        .assert_output_contains("25 * * * *")
        .assert_output_contains("uploads:clear");
}

fn create_without_the_schedule() -> Application {
    configure()
        .with_env("CHUNK_UPLOAD_SCHEDULE", "false")
        .create()
}

#[laravel::test(app = create_without_the_schedule)]
async fn the_schedule_can_be_switched_off(app: Application) {
    let listing = app.command("schedule:list").await;

    assert!(
        !listing.output().contains("uploads:clear"),
        "{}",
        listing.output()
    );
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

fn create_from_the_environment() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ChunkUploadServiceProvider);
        })
        .with_envs([
            ("CHUNK_UPLOAD_DISK", "public"),
            ("CHUNK_UPLOAD_DIRECTORY", "/incoming/parts/"),
            ("CHUNK_UPLOAD_CLEAR_AFTER", "45"),
            ("CHUNK_UPLOAD_SCHEDULE", "false"),
            ("CHUNK_UPLOAD_SCHEDULE_CRON", "5 4 * * *"),
            ("CHUNK_UPLOAD_USE_SESSION", "false"),
            ("CHUNK_UPLOAD_USE_BROWSER", "true"),
            ("CHUNK_UPLOAD_MAX_FILE_SIZE", "10"),
            ("CHUNK_UPLOAD_MAX_CHUNKS", "500"),
            ("CHUNK_UPLOAD_LOGGING_ENABLED", "true"),
        ])
        .create()
}

#[laravel::test(app = create_from_the_environment)]
async fn the_settings_come_from_the_environment(app: Application) {
    let config = app
        .scope(async || laravel::config().section::<ChunkUploadConfig>().clone())
        .await;

    assert_eq!(config.disk, "public");
    assert_eq!(config.directory, "/incoming/parts/");
    assert_eq!(config.clear_after, Duration::from_secs(45 * 60));
    assert!(!config.schedule.enabled);
    assert_eq!(config.schedule.cron, "5 4 * * *");
    assert!(!config.naming.session);
    assert!(config.naming.browser);
    assert_eq!(config.max_file_size, Some(10 * 1024 * 1024));
    assert_eq!(config.max_chunks, 500);
    assert!(config.logging);
}

fn create_with_defaults() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ChunkUploadServiceProvider);
        })
        .with_env("CHUNK_UPLOAD_MAX_FILE_SIZE", "0")
        .create()
}

#[laravel::test(app = create_with_defaults)]
async fn the_settings_have_defaults(app: Application) {
    let config = app
        .scope(async || laravel::config().section::<ChunkUploadConfig>().clone())
        .await;

    assert_eq!(config.disk, "local");
    assert_eq!(config.directory, "chunks");
    assert_eq!(config.clear_after, Duration::from_secs(3 * 3600));
    assert!(config.schedule.enabled);
    assert_eq!(config.schedule.cron, "25 * * * *");
    assert!(config.naming.session);
    assert!(!config.naming.browser);
    assert_eq!(
        config.max_file_size, None,
        "zero megabytes is no limit at all"
    );
    assert_eq!(config.max_chunks, 10_000);
    assert!(!config.logging);
    assert_eq!(config.handler_names().len(), 7);
    assert_eq!(
        ChunkUploadConfig::default().max_file_size,
        Some(2 * 1024 * 1024 * 1024)
    );
}

#[laravel::test]
async fn a_chunk_disk_that_cannot_work_stops_the_application_from_starting() {
    let cases: [(&str, &str, &str); 5] = [
        (
            "nowhere",
            "chunks",
            "`nowhere` isn't one of the application's disks. Set `CHUNK_UPLOAD_DISK`",
        ),
        (
            "s3",
            "chunks",
            "`s3` isn't a local disk. Set `CHUNK_UPLOAD_DISK`",
        ),
        (
            "work",
            "../outside",
            "The chunk folder `../outside` has to be a plain folder",
        ),
        ("work", "/", "The chunk folder `/` has to be a plain folder"),
        ("work", "", "Set `CHUNK_UPLOAD_DIRECTORY` to one"),
    ];

    for (disk, directory, problem) in cases {
        let app = configure_with(move |uploads| {
            uploads.disk = disk.to_owned();
            uploads.directory = directory.to_owned();
        })
        .create();
        let error = app.boot().await.unwrap_err().to_string();

        assert!(error.contains(problem), "{disk} / {directory:?}: {error}");
    }
}

fn create_without_the_provider() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create()
}

#[laravel::test(app = create_without_the_provider)]
async fn it_works_without_the_service_provider(app: Application) {
    // The defaults apply: the `local` disk, the `chunks` folder.
    let cleared = app
        .scope(async || clear_chunks_older_than(Duration::from_secs(365 * 24 * 3600)).await)
        .await
        .unwrap();

    assert!(cleared.deleted.is_empty());
}

#[test]
fn a_position_says_where_a_chunk_belongs() {
    assert_eq!(
        Chunk::part(2, 5).position,
        Position::Part { number: 2, of: 5 }
    );
    assert_eq!(
        Chunk::range(10, 19, 30).position,
        Position::Range {
            start: 10,
            end: 19,
            total: 30
        }
    );
}
