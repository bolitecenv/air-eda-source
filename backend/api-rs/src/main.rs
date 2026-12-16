include!("shared_api.rs");
mod edition;
use serde::Serialize;
use std::{fs, net::SocketAddr, path::PathBuf, sync::Arc};

#[path = "local/kicad_library.rs"]
mod kicad_library;
#[path = "local/pack_export.rs"]
mod pack_export;
#[path = "local/project_folders.rs"]
mod project_folders;
#[cfg(feature = "local-web")]
#[path = "local/web.rs"]
mod local_web;
mod router;
use app_state::{project_revision, revision_header, AppState};
pub(crate) use library_state::footprint_model_from_json;
pub use library_state::LibraryPaths;
use library_state::{load_footprint_library, ComponentFootprint};
#[cfg(test)]
use library_state::{FootprintBody, FootprintModel, FootprintPad};
#[cfg(test)]
use router::build_router;
use settings::{
    load_kicad_settings_from_disk, migrate_project_json_files, DEFAULT_KICAD_ROOT_PATH,
};

#[path = "local/auth.rs"]
mod auth;
#[path = "local/workspace.rs"]
mod workspace;
use db::ProjectDb;

#[cfg(not(feature = "local-web"))]
const DEFAULT_DATA_DIR: &str = "../data-local";
const DEFAULT_API_PORT: u16 = 18080;

fn data_dir() -> PathBuf {
    #[cfg(not(feature = "local-web"))]
    let default = || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DEFAULT_DATA_DIR);
    #[cfg(feature = "local-web")]
    let default = local_web::default_data_dir;
    std::env::var_os("AIR_EDA_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(default)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("info").init();
    // Before anything uses rayon: the hosted server shares its host.
    let auth_config = auth::Config::from_env();
    let hosted = matches!(auth_config, Ok(Some(_)));
    server_load::configure_threads(hosted);

    let backend_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");

    // `build-library` is the offline generator, and the only thing in this
    // binary allowed to read a KiCad install. It writes the component library
    // and exits; the server itself never opens KiCad.
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "local-web")]
    if args.iter().any(|arg| arg == "--exit-with-parent") {
        local_web::exit_when_parent_closes();
    }
    if let Some(result) = analysis::command(&args) {
        if let Err(error) = result {
            eprintln!("Analysis: {error}");
            std::process::exit(1);
        }
        return;
    }
    // A real FDTD + NF2FF calculation with a known answer (half-wave
    // dipole); release packaging and the analysis worker image run it.
    if args.first().map(String::as_str) == Some("emc-check") {
        match emc_fdtd_rs::check::self_check(2) {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("EMC solver check failed: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    // `check-kicad-runtime` is the old name, still called by release scripts.
    if matches!(
        args.first().map(String::as_str),
        Some("check-import" | "check-kicad-runtime")
    ) {
        let project =
            kicad_import::read_with_text(include_str!("../fixtures/docker-smoke.kicad_pcb"))
                .expect("KiCad smoke board import failed");
        assert!(
            project
                .board
                .texts
                .iter()
                .any(|t| t.text == "AIR-eda" && !t.strokes.is_empty()),
            "Board text import failed: {:?}",
            project.import_report
        );
        let zones = project
            .board
            .imported_zone_fills
            .as_ref()
            .expect("Saved zone import failed");
        assert_eq!(zones.zones.len(), 1);
        assert!(!zones.zones[0].regions.is_empty());
        let text =
            board_text::author_text("AIR-eda", 10., 1.5, 0., false).expect("Authored text failed");
        assert!(!text.strokes.is_empty());
        println!(
            "Import OK without KiCad: text ({}), authored text, saved zone polygons ({})",
            text.geometry_engine, zones.engine
        );
        return;
    }
    if args.first().map(String::as_str) == Some("export-kicad-family") {
        if args.len() != 4 {
            eprintln!("Usage: api-rs export-kicad-family FAMILY SOURCE_CACHE OUTPUT_JSON");
            std::process::exit(2);
        }
        if let Err(e) = pack_export::export_family(&args[1], args[2].as_ref(), args[3].as_ref()) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().map(String::as_str) == Some("build-model-assets") {
        if args.len() != 4 {
            eprintln!("Usage: api-rs build-model-assets KICAD_ROOT OUTPUT_DIR SOURCE_REVISION");
            std::process::exit(2);
        }
        if let Err(error) = model_assets::build(
            PathBuf::from(&args[1]).as_path(),
            PathBuf::from(&args[2]).as_path(),
            &args[3],
        ) {
            eprintln!("Model asset build failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().map(String::as_str) == Some("build-library") {
        let flag = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let options = build_library::Options {
            kicad_root: flag("--kicad-root").unwrap_or_else(|| DEFAULT_KICAD_ROOT_PATH.to_string()),
            limit: flag("--limit").and_then(|v| v.parse().ok()),
            dry_run: args.iter().any(|a| a == "--dry-run"),
        };
        // `--library-root` points every pass at another copy of the library,
        // e.g. one fetched from a server to prepare its update offline.
        let library_root = flag("--library-root")
            .map(PathBuf::from)
            .unwrap_or_else(|| backend_root.join("data/library"));
        let components_dir = library_root.join("components");

        // How the library's symbols compare with KiCad's. Read-only, unless
        // `--hide-mismatched` also marks the unwireable old components.
        let hide = args.iter().any(|a| a == "--hide-mismatched");
        if hide || args.iter().any(|a| a == "--compare-symbols") {
            match symbol_compare::compare(&library_root, &options.kicad_root) {
                Ok(summary) => {
                    symbol_compare::report(&summary);
                    if hide {
                        let stats = symbol_compare::hide_mismatched(&summary, options.dry_run);
                        println!(
                            "hidden from search{}",
                            if options.dry_run { " (dry run)" } else { "" }
                        );
                        println!("  newly hidden:    {}", stats.hidden);
                        println!("  already hidden:  {}", stats.already_hidden);
                        println!("  shown again:     {}", stats.shown_again);
                        let indexed = build_library::write_index(&components_dir, options.dry_run);
                        println!("  component index: {indexed}");
                    }
                    if let Some(path) = flag("--report") {
                        let serialized =
                            serde_json::to_string_pretty(&summary.rows).expect("report serializes");
                        if let Err(error) = std::fs::write(&path, serialized) {
                            eprintln!("could not write {path}: {error}");
                            std::process::exit(1);
                        }
                        println!("  report:          {path}");
                    }
                }
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            return;
        }

        // One-time migration: parts and footprints stop sharing a record.
        if args.iter().any(|a| a == "--split") {
            let stats = build_library::split_footprints(&library_root, options.dry_run);
            build_library::report_split(&stats, options.dry_run);
            let footprints = build_library::write_footprint_index(&library_root, options.dry_run);
            println!("  footprint index:     {footprints}");
            let indexed = build_library::write_index(&components_dir, options.dry_run);
            println!("  component index:     {indexed}");
            return;
        }

        // `--symbols [FILTER]` brings parts in from KiCad's symbol libraries.
        // It runs first so anything new picks up its footprint geometry in the
        // same invocation. Without a filter it would import the ~25,000 symbols
        // a KiCad install carries, so one is required.
        if args.iter().any(|a| a == "--symbols") {
            let Some(filter) = flag("--symbols").filter(|f| !f.starts_with("--")) else {
                eprintln!(
                    "--symbols needs a filter, e.g. --symbols Device (a library) or \
                     --symbols Device:R (one part). A KiCad install carries ~25,000 \
                     symbols; importing all of them is unlikely to be what you want.\n\
                     Use --symbols : to import everything anyway."
                );
                return;
            };
            let filter = if filter == ":" { String::new() } else { filter };
            let stats = build_library::import_symbols(&components_dir, &options, &filter);
            build_library::report_symbols(&stats, &options);
        }

        let footprints_dir = library_root.join("footprints");
        let stats = build_library::run(&footprints_dir, &options);
        build_library::report(&stats, &options);

        // The catalogues the API searches. Rebuilt from the files, so anything
        // written above is actually findable.
        let indexed = build_library::write_index(&components_dir, options.dry_run);
        println!("  component index:        {indexed}");
        let footprints = build_library::write_footprint_index(&library_root, options.dry_run);
        println!("  footprint index:        {footprints}");
        return;
    }

    let auth_config = auth_config.expect("invalid authentication configuration");
    let data_dir = data_dir();
    let storage_dir = data_dir.join("projects");
    fs::create_dir_all(&storage_dir).expect("failed to create project storage dir");

    let library_storage_dir = data_dir.join("library");
    let paths = LibraryPaths::new(library_storage_dir.clone());
    paths
        .ensure_dirs()
        .expect("failed to create library storage dirs");

    let kicad_settings_path = library_storage_dir.join("kicad_settings.json");
    let kicad_settings = load_kicad_settings_from_disk(&kicad_settings_path);

    // Durable project store (SQLite). Warm the in-memory cache from it, and
    // one-time-migrate any legacy per-project JSON files that predate the DB.
    let db_path = data_dir.join("air-eda.db");
    let project_db = Arc::new(ProjectDb::open(&db_path).expect("failed to open project database"));
    migrate_project_json_files(&storage_dir, &project_db);

    let mut state = AppState::new(paths.clone(), kicad_settings.root_path, project_db.clone());
    state.auth = auth_config.map(Arc::new);
    state.analysis_dir = analysis::directory();
    state.analysis_policy = analysis::policy::Policy::from_env().expect("invalid analysis policy");
    #[cfg(feature = "local-web")]
    if args.iter().any(|arg| arg == "--desktop-analysis") && state.analysis_policy.mode == "local" {
        let host = std::env::var("AIR_EDA_API_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        assert!(host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()), "desktop analysis requires loopback");
        state.analysis_policy.mode = "desktop".into();
    }
    state.server_load = Arc::new(server_load::ServerLoad::from_env(state.auth.is_some()));
    if let Some(root) = std::env::var_os("AIR_EDA_MODEL_ASSETS_DIR") {
        state.model_assets = Some(Arc::new(
            model_assets::ModelAssets::load(&PathBuf::from(root))
                .expect("invalid AIR_EDA_MODEL_ASSETS_DIR: rebuild the model assets"),
        ));
    } else {
        state.enable_local_kicad_3d = true;
    }
    // Board checks read part heights from the same models as the export:
    // the bundled pack, then shared contributions.
    board_engine_rs::board::mechanical::set_shared_model_library(Box::new(state.server_models()));

    match state.project_db.all() {
        Ok(projects) => {
            let count = projects.len();
            let mut cache = state.projects.write().await;
            for project in projects {
                cache.insert(project.id.clone(), project);
            }
            tracing::info!("loaded {} project(s) from database", count);
        }
        Err(error) => tracing::warn!("failed to load projects from database: {}", error),
    }
    project_folders::sync_all_from_disk(&state).await;

    // Footprint geometry for parts whose ref is not a KiCad `Library:Name`,
    // read from the footprint library that `api-rs build-library` writes.
    let footprints_dir = paths.root.join("footprints");
    let (initial_footprints, initial_geometry) = load_footprint_library(&footprints_dir);
    {
        let mut footprints = state.footprints.write().await;
        *footprints = initial_footprints;
    }
    {
        let mut geometry = state.footprint_geometry.write().await;
        *geometry = initial_geometry;
    }
    tracing::info!(
        "loaded {} component footprint models",
        state.footprints.read().await.len()
    );

    server_load::start_sampler(state.clone());
    project_folders::start_watcher(state.clone());
    let library_state = state.clone();
    #[cfg(feature = "local-web")]
    let desktop_analysis_dir = (state.analysis_policy.mode == "desktop").then(|| state.analysis_dir.clone());
    let app = router::workspace_router(state);

    // A second checkout (a git worktree) can serve beside the main one.
    let explicit_port = std::env::var("AIR_EDA_API_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok());
    let host = std::env::var("AIR_EDA_API_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let ip = host
        .parse()
        .expect("AIR_EDA_API_HOST must be an IP address");
    let listener = match explicit_port {
        Some(port) => tokio::net::TcpListener::bind(SocketAddr::new(ip, port))
            .await
            .expect("failed to bind TCP listener"),
        None => {
            let preferred = SocketAddr::new(ip, DEFAULT_API_PORT);
            match tokio::net::TcpListener::bind(preferred).await {
                Ok(listener) => listener,
                #[cfg(feature = "local-web")]
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                    tracing::info!(
                        "port {} is already in use; binding an ephemeral local port instead",
                        DEFAULT_API_PORT
                    );
                    tokio::net::TcpListener::bind(SocketAddr::new(ip, 0))
                        .await
                        .expect("failed to bind ephemeral TCP listener")
                }
                Err(err) => panic!("failed to bind TCP listener on {preferred}: {err}"),
            }
        }
    };

    let bound_addr = listener.local_addr().expect("failed to read listening address");
    tracing::info!("api-rs listening on {}", bound_addr);
    if let Err(error) = kicad_library::initialize(&library_state).await {
        tracing::error!("Could not initialize the local parts library: {error:?}");
    }
    #[cfg(feature = "local-web")]
    {
        if let Some(dir) = desktop_analysis_dir {
            if let Err(error) = analysis::desktop::resume(&dir) {
                tracing::error!("Could not resume desktop analysis: {error}");
            }
        }
        local_web::ready(bound_addr, &data_dir);
    }

    axum::serve(listener, app)
        .await
        .expect("api-rs server failed");
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    project_archive: &'static str,
    status: String,
    service: String,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: String,
}

#[cfg(test)]
mod board_geometry_tests;
#[cfg(test)]
mod kicad_rules_tests;
#[cfg(test)]
mod kicad_settings_tests;
#[cfg(test)]
mod kicad_stackup_tests;
