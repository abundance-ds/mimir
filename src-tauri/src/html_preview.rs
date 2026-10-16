use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
use tauri::http::{Request, Response};

const MAX_HTML: usize = 16 * 1024 * 1024;
const MAX_ASSET: u64 = 64 * 1024 * 1024;

struct Preview {
    owner: String,
    root: PathBuf,
    source: PathBuf,
    content: String,
}

fn previews() -> &'static Mutex<HashMap<String, Preview>> {
    static PREVIEWS: OnceLock<Mutex<HashMap<String, Preview>>> = OnceLock::new();
    PREVIEWS.get_or_init(Mutex::default)
}

#[derive(serde::Serialize)]
pub struct PreviewLocation {
    id: String,
    url: String,
}

#[tauri::command]
pub fn html_preview_open(
    window: tauri::WebviewWindow,
    path: String,
    content: String,
    workspace_path: Option<String>,
) -> Result<PreviewLocation, String> {
    create_preview(window.label(), &path, content, workspace_path.as_deref())
}

fn create_preview(
    owner: &str,
    path: &str,
    content: String,
    workspace: Option<&str>,
) -> Result<PreviewLocation, String> {
    if content.len() > MAX_HTML {
        return Err("This HTML file is too large to render.".into());
    }
    let source =
        fs::canonicalize(path).map_err(|error| format!("Could not open HTML file: {error}"))?;
    let extension = source.extension().and_then(|s| s.to_str()).unwrap_or("");
    if !source.is_file()
        || !["html", "htm"]
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(ext))
    {
        return Err("Select an HTML file to render.".into());
    }
    let root = workspace
        .and_then(|path| fs::canonicalize(path).ok())
        .filter(|root| root.is_dir() && source.starts_with(root))
        .unwrap_or_else(|| source.parent().unwrap().to_path_buf());
    let relative = source
        .strip_prefix(&root)
        .map_err(|error| error.to_string())?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let mut url = url::Url::parse(&format!("html-preview://{id}.localhost/"))
        .map_err(|error| error.to_string())?;
    url.path_segments_mut()
        .map_err(|_| "Invalid preview URL.")?
        .extend(relative.iter().map(|segment| segment.to_string_lossy()));
    let mut entries = previews().lock().map_err(|error| error.to_string())?;
    entries.insert(
        id.clone(),
        Preview {
            owner: owner.into(),
            root,
            source,
            content,
        },
    );
    Ok(PreviewLocation {
        id,
        url: url.into(),
    })
}

#[tauri::command]
pub fn html_preview_close(window: tauri::WebviewWindow, id: String) {
    if let Ok(mut entries) = previews().lock() {
        if entries
            .get(&id)
            .is_some_and(|entry| entry.owner == window.label())
        {
            entries.remove(&id);
        }
    }
}

pub fn close_window(owner: &str) {
    if let Ok(mut entries) = previews().lock() {
        entries.retain(|_, entry| entry.owner != owner);
    }
}

pub fn serve(request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let result = read_request(&request);
    let (status, mime, bytes) = match result {
        Ok((mime, bytes)) => (200, mime, bytes),
        Err(message) => (404, "text/plain", message.into_bytes()),
    };
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Content-Type-Options", "nosniff")
        .body(bytes)
        .expect("valid HTML preview response")
}

fn read_request(request: &Request<Vec<u8>>) -> Result<(&'static str, Vec<u8>), String> {
    if request.method() != "GET" {
        return Err("Only file reads are supported.".into());
    }
    let id = request
        .uri()
        .host()
        .and_then(|host| host.strip_suffix(".localhost"))
        .ok_or("Unknown preview.")?;
    // A file URL decodes percent escapes without treating '+' as a space.
    let decoded = url::Url::parse(&format!("file://{}", request.uri().path()))
        .map_err(|error| error.to_string())?
        .to_file_path()
        .map_err(|_| "Invalid file path.")?;
    let relative = decoded
        .strip_prefix("/")
        .map_err(|_| "Invalid file path.")?;
    let entries = previews().lock().map_err(|error| error.to_string())?;
    let entry = entries.get(id).ok_or("This rendered tab is closed.")?;
    let file = fs::canonicalize(entry.root.join(relative)).map_err(|error| error.to_string())?;
    if !file.starts_with(&entry.root) || !file.is_file() {
        return Err("File is outside the preview folder.".into());
    }
    if file == entry.source {
        return Ok((
            "text/html; charset=utf-8",
            entry.content.as_bytes().to_vec(),
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(&file)
        .map_err(|error| error.to_string())?
        .take(MAX_ASSET + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_ASSET {
        return Err("This preview asset is too large.".into());
    }
    Ok((content_type(&file), bytes))
}

fn content_type(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_buffer_and_relative_assets_without_app_injection() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("pages")).unwrap();
        let source = dir.path().join("pages/a + b %20 # ü.HTML");
        fs::write(&source, "disk").unwrap();
        fs::write(dir.path().join("style.css"), "body { color: red }").unwrap();
        let location = create_preview(
            "preview-test",
            source.to_str().unwrap(),
            "<h1>Unsaved</h1>".into(),
            dir.path().to_str(),
        )
        .unwrap();
        let response = serve(Request::builder().uri(&location.url).body(vec![]).unwrap());
        assert_eq!(response.status(), 200);
        assert_eq!(response.body(), b"<h1>Unsaved</h1>");
        assert_eq!(fs::read_to_string(&source).unwrap(), "disk");
        let asset = url::Url::parse(&location.url)
            .unwrap()
            .join("../style.css")
            .unwrap();
        let response = serve(Request::builder().uri(asset.as_str()).body(vec![]).unwrap());
        assert_eq!(
            response.headers()["Content-Type"],
            "text/css; charset=utf-8"
        );
        assert_eq!(response.body(), b"body { color: red }");
        assert_eq!(response.headers()["Cache-Control"], "no-store");
        close_window("preview-test");
        assert_eq!(
            serve(Request::builder().uri(&location.url).body(vec![]).unwrap()).status(),
            404
        );
    }

    #[cfg(unix)]
    #[test]
    fn denies_symlink_escape_and_non_html_entries() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let source = dir.path().join("index.htm");
        fs::write(&source, "page").unwrap();
        fs::write(outside.path().join("private.txt"), "private").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();
        let location =
            create_preview("escape-test", source.to_str().unwrap(), "page".into(), None).unwrap();
        let asset = url::Url::parse(&location.url)
            .unwrap()
            .join("escape/private.txt")
            .unwrap();
        assert_eq!(
            serve(Request::builder().uri(asset.as_str()).body(vec![]).unwrap()).status(),
            404
        );
        assert!(create_preview(
            "escape-test",
            outside.path().join("private.txt").to_str().unwrap(),
            "".into(),
            None
        )
        .is_err());
        close_window("escape-test");
    }

    #[test]
    fn enforces_source_and_asset_limits() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("index.html");
        fs::write(&source, "page").unwrap();
        assert!(create_preview(
            "limit-test",
            source.to_str().unwrap(),
            "x".repeat(MAX_HTML + 1),
            None
        )
        .is_err());
        let location =
            create_preview("limit-test", source.to_str().unwrap(), "page".into(), None).unwrap();
        let asset = dir.path().join("large.txt");
        fs::File::create(&asset)
            .unwrap()
            .set_len(MAX_ASSET + 1)
            .unwrap();
        let asset_url = url::Url::parse(&location.url)
            .unwrap()
            .join("large.txt")
            .unwrap();
        let response = serve(
            Request::builder()
                .uri(asset_url.as_str())
                .body(vec![])
                .unwrap(),
        );
        assert_eq!(response.status(), 404);
        assert_eq!(response.body(), b"This preview asset is too large.");
        close_window("limit-test");
    }

    #[test]
    fn rejects_encoded_traversal_and_writes_and_keeps_other_windows() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let source = project.join("index.html");
        fs::write(&source, "disk").unwrap();
        fs::write(dir.path().join("private.txt"), "private").unwrap();
        let first = create_preview(
            "first-window-test",
            source.to_str().unwrap(),
            "first".into(),
            None,
        )
        .unwrap();
        let second = create_preview(
            "second-window-test",
            source.to_str().unwrap(),
            "second".into(),
            None,
        )
        .unwrap();
        let escape = format!("html-preview://{}.localhost/%2e%2e%2fprivate.txt", first.id);
        assert_eq!(
            serve(Request::builder().uri(escape).body(vec![]).unwrap()).status(),
            404
        );
        assert_eq!(
            serve(
                Request::builder()
                    .method("POST")
                    .uri(&first.url)
                    .body(b"overwrite".to_vec())
                    .unwrap()
            )
            .status(),
            404
        );
        assert_eq!(fs::read_to_string(&source).unwrap(), "disk");
        close_window("first-window-test");
        assert_eq!(
            serve(Request::builder().uri(&first.url).body(vec![]).unwrap()).status(),
            404
        );
        assert_eq!(
            serve(Request::builder().uri(&second.url).body(vec![]).unwrap()).body(),
            b"second"
        );
        close_window("second-window-test");
    }
}
