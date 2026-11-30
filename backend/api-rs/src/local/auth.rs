//! Single-user API. Browser clients and the listening socket must both be local.
use crate::AppState;
pub(crate) use axum::extract::State;
use axum::{
    extract::Request,
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::net::IpAddr;

pub(crate) enum Config {}
impl Config {
    pub(crate) fn from_env() -> Result<Option<Self>, String> {
        if std::env::var("AIR_EDA_AUTH_MODE").is_ok_and(|mode| mode != "local") {
            return Err("The OSS API only supports local mode".into());
        }
        let host = std::env::var("AIR_EDA_API_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        if !host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
            return Err("The OSS API requires a loopback bind address".into());
        }
        Ok(None)
    }
}

fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub(crate) async fn loopback_request(request: Request, next: Next) -> Response {
    let headers = request.headers();
    let local_host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse::<axum::http::uri::Authority>().ok())
        .is_some_and(|a| loopback(a.host()));
    let local_origin = headers.get(header::ORIGIN).is_none_or(|value| {
        value
            .to_str()
            .ok()
            .and_then(|s| url::Url::parse(s).ok())
            .is_some_and(|url| {
                matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(loopback)
            })
    });
    if !local_host || !local_origin {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(crate::ErrorResponse {
                error: "Local API requires a loopback host and origin".into(),
            }),
        )
            .into_response();
    }
    next.run(request).await
}

pub(crate) fn is_administrator(_: &AppState) -> bool {
    true
}
pub(crate) fn stream_authorized(_: &AppState, _: &HeaderMap, _: &str) -> bool {
    true
}
