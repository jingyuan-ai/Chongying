use chongying_core::{
    AddRootsRequest, CleanRequest, DropRequest, Engine, ForgetRequest, ListRequest, RefreshRequest,
    RemoveRootRequest, ResolveRequest, ScanRequest,
};
use tauri::State;

fn engine(state: &State<'_, Engine>) -> Engine {
    // `State` 自己实现了 Clone，克隆的是守卫。要复制里面的 Engine，得先取出内部引用。
    state.inner().clone()
}

async fn spawn<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, chongying_core::Error> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())?
        .map_err(|err| err.to_string())
}

#[tauri::command]
async fn bootstrap(state: State<'_, Engine>) -> Result<chongying_core::Bootstrap, String> {
    let engine = engine(&state);
    spawn(move || engine.bootstrap()).await
}

#[tauri::command]
async fn duplicates(
    state: State<'_, Engine>,
    request: ListRequest,
) -> Result<chongying_core::DuplicatePage, String> {
    let engine = engine(&state);
    spawn(move || {
        engine.list_duplicates(
            request.offset.unwrap_or(0),
            request.limit.unwrap_or(20),
            request.query,
            request.include_resolved.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
async fn missing(
    state: State<'_, Engine>,
    request: ListRequest,
) -> Result<chongying_core::MissingPage, String> {
    let engine = engine(&state);
    spawn(move || {
        engine.list_missing(
            request.offset.unwrap_or(0),
            request.limit.unwrap_or(100),
            request.query,
        )
    })
    .await
}

#[tauri::command]
async fn progress(state: State<'_, Engine>) -> Result<chongying_core::ProgressSnapshot, String> {
    Ok(engine(&state).progress())
}

#[tauri::command]
async fn add_roots(
    state: State<'_, Engine>,
    request: AddRootsRequest,
) -> Result<chongying_core::AddRootsResponse, String> {
    let engine = engine(&state);
    spawn(move || engine.add_roots(request.paths)).await
}

#[tauri::command]
async fn remove_root(
    state: State<'_, Engine>,
    request: RemoveRootRequest,
) -> Result<chongying_core::RemoveRootReport, String> {
    let engine = engine(&state);
    spawn(move || engine.remove_root(&request.path)).await
}

#[tauri::command]
async fn start_scan(
    state: State<'_, Engine>,
    request: ScanRequest,
) -> Result<chongying_core::JobStart, String> {
    let engine = engine(&state);
    spawn(move || engine.start_scan(request.roots.unwrap_or_default(), request.force.unwrap_or(false)))
        .await
}

#[tauri::command]
async fn start_refresh(
    state: State<'_, Engine>,
    request: RefreshRequest,
) -> Result<chongying_core::JobStart, String> {
    let engine = engine(&state);
    spawn(move || engine.start_refresh(request.force.unwrap_or(false))).await
}

#[tauri::command]
fn cancel_job(state: State<'_, Engine>) {
    engine(&state).cancel();
}

#[tauri::command]
async fn resolve_group(
    state: State<'_, Engine>,
    request: ResolveRequest,
) -> Result<chongying_core::ResolveReport, String> {
    let engine = engine(&state);
    spawn(move || engine.resolve(&request.md5, request.keep_all, request.keep_path.as_deref())).await
}

#[tauri::command]
async fn clean_records(
    state: State<'_, Engine>,
    request: CleanRequest,
) -> Result<chongying_core::CleanReport, String> {
    let engine = engine(&state);
    spawn(move || engine.clean(&request.mode)).await
}

#[tauri::command]
async fn drop_records(
    state: State<'_, Engine>,
    request: DropRequest,
) -> Result<chongying_core::CleanReport, String> {
    let engine = engine(&state);
    spawn(move || engine.drop_records(request.paths)).await
}

#[tauri::command]
async fn forget_resolutions(
    state: State<'_, Engine>,
    request: ForgetRequest,
) -> Result<chongying_core::ForgetReport, String> {
    let engine = engine(&state);
    spawn(move || {
        engine.forget(
            request.all.unwrap_or(false),
            request.md5.as_deref(),
            request.paths.as_deref(),
        )
    })
    .await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let engine = Engine::open_default().unwrap_or_else(|err| {
        eprintln!("打不开本地数据库：{err}");
        std::process::exit(1);
    });
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(engine)
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            duplicates,
            missing,
            progress,
            add_roots,
            remove_root,
            start_scan,
            start_refresh,
            cancel_job,
            resolve_group,
            clean_records,
            drop_records,
            forget_resolutions
        ])
        .run(tauri::generate_context!())
        .expect("重影窗口启动失败");
}
