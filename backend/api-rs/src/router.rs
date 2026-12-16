#[path = "local/agents.rs"]
mod agents;
use crate::AppState;
#[cfg(feature = "local-web")]
use axum::routing::get;
use axum::{middleware, Router};

pub(crate) fn workspace_router(state: AppState) -> Router {
    let router = build_router();
    #[cfg(feature = "local-web")]
    let router = router.fallback_service(
        get(crate::local_web::asset).fallback(|| async { axum::http::StatusCode::NOT_FOUND }),
    );
    let router = router.layer(middleware::from_fn_with_state(
        state.clone(),
        crate::server_load::track,
    ));
    let router = router.layer(middleware::from_fn(crate::auth::loopback_request));
    router.with_state(state)
}

pub(crate) fn build_router() -> Router<AppState> {
    let router = Router::new();
    let router = router.merge(crate::kicad_library::routes());
    let router = router.merge(crate::project_folders::routes());
    agents::mount(crate::design_routes::mount(router))
}
