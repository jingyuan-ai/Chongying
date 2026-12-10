use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chongying_core::{
    AddRootsRequest, CleanRequest, DropRequest, Engine, Error, ForgetRequest, ListRequest,
    RefreshRequest, RemoveRootRequest, ResolveRequest, ScanRequest, VERSION,
};
use serde_json::json;
use tower_http::services::{ServeDir, ServeFile};

#[tokio::main]
async fn main() {
    let engine = Engine::open_default().unwrap_or_else(|err| {
        eprintln!("打不开本地数据库：{err}");
        std::process::exit(1);
    });
    let port: u16 = std::env::var("CHONGYING_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(47331);
    let bind = std::env::var("CHONGYING_BIND").unwrap_or_else(|_| "127.0.0.1".into());
    let addr: SocketAddr = format!("{bind}:{port}").parse().unwrap_or_else(|_| {
        eprintln!("地址 {bind}:{port} 无效");
        std::process::exit(1);
    });
    if !addr.ip().is_loopback() {
        eprintln!("开发服务只监听本机。请把 CHONGYING_BIND 留空，或设为 127.0.0.1。");
        std::process::exit(1);
    }

    let app = router(engine.clone());
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap_or_else(|err| {
        eprintln!("无法监听 {addr}：{err}");
        std::process::exit(1);
    });
    eprintln!("重影开发服务  http://{addr}");
    eprintln!("数据库  {}", engine.db_path().display());
    eprintln!("界面由 Vite 提供时，请打开 http://127.0.0.1:47321");

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .unwrap_or_else(|err| {
            eprintln!("服务中断：{err}");
        });
}

fn router(engine: Engine) -> Router {
    let mut router = Router::new()
        .route("/api/health", get(health))
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/duplicates", get(duplicates))
        .route("/api/missing", get(missing))
        .route("/api/progress", get(progress))
        .route("/api/roots", post(add_roots))
        .route("/api/roots/remove", post(remove_root))
        .route("/api/scan", post(start_scan))
        .route("/api/refresh", post(start_refresh))
        .route("/api/cancel", post(cancel))
        .route("/api/resolve", post(resolve))
        .route("/api/clean", post(clean))
        .route("/api/records/drop", post(drop_records))
        .route("/api/resolutions/forget", post(forget))
        .with_state(engine);
    if let Some(dist) = dist_dir() {
        let index = dist.join("index.html");
        let service = ServeDir::new(&dist).not_found_service(ServeFile::new(index));
        router = router.fallback_service(service);
    }
    router
}

fn dist_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var("CHONGYING_DIST").ok().map(PathBuf::from),
        Some(PathBuf::from("dist")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|path| path.join("index.html").is_file())
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "ok": true, "version": VERSION }))
}

async fn bootstrap(State(engine): State<Engine>) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || Ok(serde_json::to_value(engine.bootstrap()?)?)).await?;
    Ok(Json(value))
}

async fn duplicates(
    State(engine): State<Engine>,
    Query(request): Query<ListRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        let page = engine.list_duplicates(
            request.offset.unwrap_or(0),
            request.limit.unwrap_or(20),
            request.query,
            request.include_resolved.unwrap_or(false),
        )?;
        Ok(serde_json::to_value(page)?)
    })
    .await?;
    Ok(Json(value))
}

async fn missing(
    State(engine): State<Engine>,
    Query(request): Query<ListRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        let page = engine.list_missing(
            request.offset.unwrap_or(0),
            request.limit.unwrap_or(100),
            request.query,
        )?;
        Ok(serde_json::to_value(page)?)
    })
    .await?;
    Ok(Json(value))
}

async fn progress(State(engine): State<Engine>) -> Json<serde_json::Value> {
    Json(serde_json::to_value(engine.progress()).unwrap_or(json!({})))
}

async fn add_roots(
    State(engine): State<Engine>,
    Json(request): Json<AddRootsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || Ok(serde_json::to_value(engine.add_roots(request.paths)?)?)).await?;
    Ok(Json(value))
}

async fn remove_root(
    State(engine): State<Engine>,
    Json(request): Json<RemoveRootRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value =
        block(move || Ok(serde_json::to_value(engine.remove_root(&request.path)?)?)).await?;
    Ok(Json(value))
}

async fn start_scan(
    State(engine): State<Engine>,
    Json(request): Json<ScanRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        let started = engine.start_scan(request.roots.unwrap_or_default(), request.force.unwrap_or(false))?;
        Ok(serde_json::to_value(started)?)
    })
    .await?;
    Ok(Json(value))
}

async fn start_refresh(
    State(engine): State<Engine>,
    Json(request): Json<RefreshRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        Ok(serde_json::to_value(engine.start_refresh(request.force.unwrap_or(false))?)?)
    })
    .await?;
    Ok(Json(value))
}

async fn cancel(State(engine): State<Engine>) -> Json<serde_json::Value> {
    engine.cancel();
    Json(json!({ "cancelled": true }))
}

async fn resolve(
    State(engine): State<Engine>,
    Json(request): Json<ResolveRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        let report = engine.resolve(&request.md5, request.keep_all, request.keep_path.as_deref())?;
        Ok(serde_json::to_value(report)?)
    })
    .await?;
    Ok(Json(value))
}

async fn clean(
    State(engine): State<Engine>,
    Json(request): Json<CleanRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || Ok(serde_json::to_value(engine.clean(&request.mode)?)?)).await?;
    Ok(Json(value))
}

async fn drop_records(
    State(engine): State<Engine>,
    Json(request): Json<DropRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value =
        block(move || Ok(serde_json::to_value(engine.drop_records(request.paths)?)?)).await?;
    Ok(Json(value))
}

async fn forget(
    State(engine): State<Engine>,
    Json(request): Json<ForgetRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = block(move || {
        Ok(serde_json::to_value(engine.forget(
            request.all.unwrap_or(false),
            request.md5.as_deref(),
            request.paths.as_deref(),
        )?)?)
    })
    .await?;
    Ok(Json(value))
}

async fn block<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(err) => Err(ApiError(Error::msg(format!("后台任务中断：{err}")))),
    }
}

struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(error: Error) -> Self {
        Self(error)
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(error: serde_json::Error) -> Self {
        Self(Error::msg(format!("无法生成响应：{error}")))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            Error::Busy => StatusCode::CONFLICT,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({ "error": self.0.to_string() }))).into_response()
    }
}
