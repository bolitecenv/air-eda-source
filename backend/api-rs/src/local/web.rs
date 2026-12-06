//! Browser entry point for the packaged, single-user server.
use axum::{
    body::Bytes,
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use rust_embed::Embed;
use std::{net::SocketAddr, path::PathBuf};

#[derive(Embed)]
#[folder = "../../frontend/web/dist-oss/"]
struct WebAssets;

pub(crate) fn default_data_dir() -> PathBuf {
    directories_next::BaseDirs::new()
        .expect("Set AIR_EDA_DATA_DIR to a writable directory")
        .data_local_dir()
        .join("AIR-eda")
}

pub(crate) async fn asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let name = if path.is_empty() { "index.html" } else { path };
    let Some(file) = WebAssets::get(name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = mime_guess::from_path(name).first_or_octet_stream();
    let bytes = match file.data {
        std::borrow::Cow::Borrowed(data) => Bytes::from_static(data),
        std::borrow::Cow::Owned(data) => Bytes::from(data),
    };
    ([(header::CONTENT_TYPE, content_type.as_ref())], bytes).into_response()
}

/// The desktop launcher owns the write end. The OS also closes it on a crash.
pub(crate) fn exit_when_parent_closes() {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        std::process::exit(0);
    });
}

pub(crate) fn ready(addr: SocketAddr, data_dir: &std::path::Path) {
    let url = format!("http://{addr}/");
    println!(
        "AIR-eda: {url}\nProject data: {}\nPress Ctrl+C to stop.",
        data_dir.display()
    );
    if !std::env::args().any(|arg| arg == "--no-browser") {
        if let Err(error) = crate::analysis::open_browser(&url) {
            eprintln!("Open {url} in your browser ({error}).");
        }
    }
}
