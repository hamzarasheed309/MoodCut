//! HTTP server: embedded web GUI, REST API, WebSocket events, preview video
//! streaming, and the MCP Streamable HTTP endpoint (`/mcp`).

use crate::engine::Engine;
use crate::mcp::Mcp;
use crate::render::encode::{self, RenderOpts};
use anyhow::Result;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use rust_embed::RustEmbed;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(RustEmbed)]
#[folder = "../../gui/dist"]
struct Assets;

pub struct ServeOpts {
    pub host: String,
    pub port: u16,
    /// Required for every request (serve --token / --public).
    pub token: Option<String>,
    pub open_window: bool,
    /// Start a public tunnel at startup (moodcut connect).
    pub tunnel: bool,
    /// Use this public base URL instead of a tunnel (own domain / Tailscale Funnel).
    pub public_url: Option<String>,
}

struct AppState {
    eng: Arc<Engine>,
    mcp: Arc<Mcp>,
    token: Option<String>,
    /// Token that remote (tunneled / LAN) requests must carry.
    remote_token: parking_lot::RwLock<Option<String>>,
    tunnel: Mutex<Option<crate::tunnel::Tunnel>>,
    public_url: parking_lot::RwLock<Option<String>>,
    port: u16,
    cache: Mutex<HashMap<String, (Vec<u8>, &'static str)>>,
    /// Rendered monitor frames by revision/time/size: scrubbing back over frames is instant.
    frame_cache: Mutex<FrameCache>,
    thumb_slots: tokio::sync::Semaphore,
    /// Waveform peak files being made (each decodes a whole audio track once).
    wave_slots: tokio::sync::Semaphore,
    /// FFmpeg install from the editor: (running, last status line, error)
    ff_setup: Arc<Mutex<(bool, String, Option<String>)>>,
    /// Live previews of HTML graphics open in the editor, by their unguessable token.
    previews: Mutex<HashMap<String, PreviewSession>>,
}

/// One live preview page (`/gfx-preview/<token>/`) and what it may load.
struct PreviewSession {
    page: Arc<String>,
    dir: std::path::PathBuf,
    media: Arc<std::collections::BTreeMap<String, std::path::PathBuf>>,
    touched: std::time::Instant,
}

type St = Arc<AppState>;

/// The running server's state, so the window can clean up when the program quits.
static LIVE: std::sync::OnceLock<St> = std::sync::OnceLock::new();

/// Stops what outlives a closed window: a web link (tunnel process) started from the editor.
pub fn shutdown() {
    if let Some(st) = LIVE.get() {
        *st.tunnel.lock() = None;
    }
}

pub fn random_token() -> String {
    crate::tunnel::random_token()
}

pub async fn serve(eng: Arc<Engine>, o: ServeOpts) -> Result<()> {
    // a long-running session: background proxies are welcome (the project's heavy footage too)
    eng.proxies.set_active();
    let media = eng.st.read().p.media.clone();
    eng.proxies.request(&media, false);
    let mcp = Arc::new(Mcp::new(Ok(eng.clone())));
    let remote = if o.tunnel || o.public_url.is_some() { Some(o.token.clone().unwrap_or_else(crate::tunnel::persistent_token)) } else { o.token.clone() };
    let st: St = Arc::new(AppState {
        eng: eng.clone(),
        mcp,
        token: o.token.clone(),
        remote_token: parking_lot::RwLock::new(remote),
        tunnel: Mutex::new(None),
        public_url: parking_lot::RwLock::new(o.public_url.clone()),
        port: o.port,
        cache: Mutex::new(HashMap::new()),
        frame_cache: Mutex::new(FrameCache::default()),
        thumb_slots: tokio::sync::Semaphore::new(4),
        wave_slots: tokio::sync::Semaphore::new(2),
        ff_setup: Arc::new(Mutex::new((false, String::new(), None))),
        previews: Mutex::new(HashMap::new()),
    });
    let _ = LIVE.set(st.clone());
    let app = Router::new()
        .route("/api/ping", get(api_ping))
        .route("/api/state", get(api_state))
        .route("/api/edit", post(api_edit))
        .route("/api/project", post(api_project))
        .route("/api/unsaved", get(api_unsaved))
        .route("/api/import", post(api_import))
        .route("/api/frame", get(api_frame))
        .route("/api/thumb", get(api_thumb))
        .route("/api/waveform", get(api_waveform))
        .route("/api/stream", get(api_stream))
        .route("/api/render", post(api_render))
        .route("/api/jobs", get(api_jobs))
        .route("/api/catalog", get(api_catalog))
        .route("/api/fs", get(api_fs))
        .route("/api/dialog", post(api_dialog))
        .route("/api/log", get(api_log))
        .route("/api/analyze", post(api_analyze))
        .route("/api/ws", get(api_ws))
        .route("/fonts/{name}", get(font_file))
        .route("/api/reveal", post(api_reveal))
        .route("/api/shell", post(api_shell))
        .route("/api/graphic", get(api_graphic_get).post(api_graphic))
        .route("/api/graphic/preview", post(api_graphic_preview))
        .route("/api/graphic/editable", post(api_graphic_editable))
        .route("/api/graphic/refresh", post(api_graphic_refresh))
        .route("/gfx-preview/{tok}/", get(gfx_preview_index))
        .route("/gfx-preview/{tok}/{*rest}", get(gfx_preview_file))
        .route("/api/check", post(api_check))
        .route("/api/scope", get(api_scope))
        .route("/api/history", get(api_history))
        .route("/api/layer", get(api_layer))
        .route("/api/tunnel", post(api_tunnel))
        .route("/api/setup/ffmpeg", post(api_setup_ffmpeg))
        .route("/api/proxy", get(api_proxy).post(api_proxy))
        .route("/api/ai/clients", get(api_ai_clients))
        .route("/api/ai/install", post(api_ai_install))
        .route("/api/ai/services", get(api_ai_services).post(api_ai_services))
        .route("/api/voice", get(api_voice).post(api_voice))
        .route("/api/video", get(api_video).post(api_video))
        .route("/mcp", post(mcp_post).get(mcp_get).delete(mcp_delete))
        .route("/mcp/{token}", post(mcp_post_tok).get(mcp_get).delete(mcp_delete))
        .fallback(static_file)
        .layer(middleware::from_fn_with_state(st.clone(), guard))
        // HTML graphics with embedded images, big imports and scripts are fine
        .layer(axum::extract::DefaultBodyLimit::max(256 << 20))
        .with_state(st.clone());
    let addr = format!("{}:{}", o.host, o.port);
    let listener = tokio::net::TcpListener::bind(&addr).await.map_err(|e| anyhow::anyhow!("can't listen on {addr}: {e}"))?;
    write_instance(o.port);
    let url = format!("http://127.0.0.1:{}", o.port);
    eprintln!("MoodCut {} — GUI {url}  |  MCP {url}/mcp", crate::VERSION);
    if let Some(t) = &o.token {
        eprintln!("token auth on. MCP URL with token: {url}/mcp/{t}  (or header Authorization: Bearer {t})");
    }
    if let Some(base) = &o.public_url {
        let tok = st.remote_token.read().clone().unwrap_or_default();
        let c = crate::tunnel::connector_url(base, &tok);
        eprintln!("\n{}\n", crate::tunnel::instructions(&c));
        if crate::tunnel::copy_to_clipboard(&c) {
            eprintln!("(connector URL copied to the clipboard)");
        }
    } else if o.tunnel {
        let st2 = st.clone();
        tokio::task::spawn_blocking(move || match crate::tunnel::start(st2.port) {
            Ok(t) => {
                let tok = st2.remote_token.read().clone().unwrap_or_default();
                let c = crate::tunnel::connector_url(&t.url, &tok);
                eprintln!("\n{}\n", crate::tunnel::instructions(&c));
                if crate::tunnel::copy_to_clipboard(&c) {
                    eprintln!("(connector URL copied to the clipboard)");
                }
                *st2.tunnel.lock() = Some(t);
            }
            Err(e) => eprintln!("! tunnel failed: {e:#}\n  You can still use a tunnel of your own: moodcut connect --url https://your-host"),
        });
    }
    // background decoder cleanup
    let e2 = eng.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
            e2.frames.gc(60.0);
        }
    });
    if o.open_window {
        let u = match &o.token {
            Some(t) => format!("{url}/?token={t}"),
            None => url.clone(),
        };
        std::thread::spawn(move || open_window(&u));
    }
    axum::serve(listener, app).await?;
    Ok(())
}

fn local_host(h: &str) -> bool {
    let h = h.trim();
    let host = if h.starts_with('[') { h.split(']').next().map(|x| format!("{x}]")).unwrap_or_default() } else { h.split(':').next().unwrap_or(h).to_string() };
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]" | "tauri.localhost")
}

/// A request is remote when it came through a proxy/tunnel or names a
/// non-local host (LAN, tunnel hostname): those always need a token.
fn is_remote(headers: &HeaderMap) -> bool {
    let fwd = ["x-forwarded-for", "x-forwarded-host", "forwarded", "cf-connecting-ip", "cf-ray", "x-real-ip"].iter().any(|h| headers.contains_key(*h));
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("127.0.0.1");
    fwd || !local_host(host)
}

/// Token auth + DNS-rebinding / cross-site protection.
async fn guard(State(st): State<St>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let path = req.uri().path().to_string();
    // OAuth discovery probes (claude.ai, ChatGPT): this server is token-in-URL, no OAuth
    if path.starts_with("/.well-known/") {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response();
    }
    let q = req.uri().query().unwrap_or("").to_string();
    let bearer = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(|s| s.to_string());
    let cookie_tok = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()).and_then(|c| c.split(';').find_map(|kv| kv.trim().strip_prefix("mc_token=").map(|s| s.to_string())));
    let query_tok = q.split('&').find_map(|kv| kv.strip_prefix("token=").map(|s| s.to_string()));
    let path_tok = path.strip_prefix("/mcp/").map(|s| s.to_string());
    let given = [bearer, cookie_tok, query_tok.clone(), path_tok];
    let matches = |t: &Option<String>| t.as_ref().is_some_and(|t| given.iter().any(|g| g.as_deref() == Some(t.as_str())));
    let remote_tok = st.remote_token.read().clone();
    let remote = is_remote(headers);
    let authed = if remote {
        matches(&st.token) || matches(&remote_tok)
    } else {
        st.token.is_none() || matches(&st.token) || matches(&remote_tok)
    };
    if remote && st.token.is_none() && remote_tok.is_none() {
        return (StatusCode::FORBIDDEN, "remote access is off: start it with `moodcut connect` (or Connect AI > web link)").into_response();
    }
    // a graphic's live preview runs sandboxed (no origin, no cookies): its unguessable
    // token in the path is the permission, given out only to the editor by /api/graphic/preview
    if path.starts_with("/gfx-preview/") && matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD) {
        return next.run(req).await;
    }
    // browsers: only this app's own local pages may call it without a token; MCP
    // also answers allow-listed browser tools on this computer (MCP Inspector). Not
    // every local page: HTML graphics render on a throwaway 127.0.0.1 port, and their
    // scripts must never reach the editor.
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
    let mcp_path = path == "/mcp" || path.starts_with("/mcp/");
    let mut cors_origin: Option<String> = None;
    if let Some(origin) = &origin {
        let o_host = origin.split("://").nth(1).unwrap_or("").trim_end_matches('/');
        let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
        let same_local = local_host(o_host) && o_host.eq_ignore_ascii_case(host);
        let token_given = matches(&st.token) || matches(&remote_tok);
        let local_tool = mcp_path && !remote && allowed_tool_origin(origin);
        if !same_local && !token_given && !local_tool {
            return (StatusCode::FORBIDDEN, "cross-origin request rejected").into_response();
        }
        if mcp_path && !same_local {
            cors_origin = Some(origin.clone());
        }
    }
    if req.method() == axum::http::Method::OPTIONS && mcp_path {
        let mut r = StatusCode::NO_CONTENT.into_response();
        add_cors(&mut r, cors_origin.as_deref());
        return r;
    }
    let public_path = !remote && (path == "/api/ping" || (!path.starts_with("/api/") && !path.starts_with("/mcp")));
    if !authed && !public_path {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or invalid token"}))).into_response();
    }
    let mut resp = next.run(req).await;
    add_cors(&mut resp, cors_origin.as_deref());
    if let Some(qt) = query_tok {
        if matches(&Some(qt.clone())) && (st.token.as_deref() == Some(qt.as_str()) || remote_tok.as_deref() == Some(qt.as_str())) {
            if let Ok(v) = HeaderValue::from_str(&format!("mc_token={qt}; Path=/; SameSite=Strict; HttpOnly")) {
                resp.headers_mut().insert(header::SET_COOKIE, v);
            }
        }
    }
    resp
}

/// Browser origins (besides the editor itself) allowed to call /mcp without a
/// token: MCP Inspector's default page, and any listed in MOODCUT_ALLOW_ORIGINS
/// (comma separated, e.g. `http://localhost:3000`). Only local hosts count.
fn allowed_tool_origin(origin: &str) -> bool {
    let o = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    let host = o.split("://").nth(1).unwrap_or("");
    if !local_host(host) {
        return false;
    }
    let port = host.rsplit_once(':').map(|(_, p)| p).unwrap_or("");
    if port == "6274" {
        return true;
    }
    std::env::var("MOODCUT_ALLOW_ORIGINS").map(|v| v.split(',').any(|a| a.trim().trim_end_matches('/').eq_ignore_ascii_case(&o))).unwrap_or(false)
}

/// CORS headers for MCP requests from browser tools on this computer.
fn add_cors(r: &mut Response, origin: Option<&str>) {
    let Some(o) = origin.and_then(|o| HeaderValue::from_str(o).ok()) else { return };
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, DELETE, OPTIONS"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type, authorization, mcp-session-id, mcp-protocol-version, last-event-id"));
    h.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("mcp-session-id"));
    h.insert(header::VARY, HeaderValue::from_static("origin"));
}

/// Where the running editor listens, so `moodcut mcp` and a second launch can find it.
fn instance_file() -> std::path::PathBuf {
    crate::config::ensure_data_dir().join("instance.json")
}

fn write_instance(port: u16) {
    let _ = std::fs::write(instance_file(), json!({"port": port, "pid": std::process::id(), "version": crate::VERSION}).to_string());
}

/// The port in the instance file (may be stale: check it with `running_instance`).
pub fn instance_port() -> Option<u16> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(instance_file()).ok()?).ok()?;
    v["port"].as_u64().map(|p| p as u16)
}

/// Tiny blocking HTTP request to a local port (no async runtime needed).
pub fn local_request(port: u16, method: &str, path: &str, body: Option<&str>, timeout_ms: u64) -> Option<(u16, String)> {
    use std::io::{Read, Write};
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let t = std::time::Duration::from_millis(timeout_ms);
    let mut s = std::net::TcpStream::connect_timeout(&addr, t).ok()?;
    s.set_read_timeout(Some(t * 10)).ok()?;
    s.set_write_timeout(Some(t)).ok()?;
    let body = body.unwrap_or("");
    let req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, rest) = text.split_once("\r\n\r\n")?;
    let code = head.lines().next()?.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
    Some((code, if chunked { crate::mcp::stdio::dechunk(rest) } else { rest.to_string() }))
}

/// `/api/ping` of a MoodCut listening on `port`, if one is.
pub fn running_instance(port: u16) -> Option<Value> {
    let (code, body) = local_request(port, "GET", "/api/ping", None, 400)?;
    let v: Value = serde_json::from_str(&body).ok()?;
    (code == 200 && v["app"] == "moodcut").then_some(v)
}

/// A MoodCut already running here: on `port`, or where the instance file says.
pub fn find_instance(port: u16) -> Option<(u16, Value)> {
    if let Some(v) = running_instance(port) {
        return Some((port, v));
    }
    let p = instance_port().filter(|p| *p != port)?;
    running_instance(p).map(|v| (p, v))
}

/// `port` if it is free, else the next free one (up to 20 higher).
pub fn free_port(port: u16) -> u16 {
    (port..port.saturating_add(20)).find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap_or(port)
}

async fn api_ping(State(st): State<St>) -> Response {
    let (path, name, dirty) = {
        let s = st.eng.st.read();
        (s.path.as_ref().map(|p| p.to_string_lossy().to_string()), s.p.name.clone(), s.dirty)
    };
    let rendering = st.eng.jobs.lock().iter().filter(|j| j.result.lock().is_none()).count();
    Json(json!({"app": "moodcut", "version": crate::VERSION, "port": st.port, "path": path, "name": name, "dirty": dirty, "rendering": rendering})).into_response()
}

/// Window control for a second launch: bring the open editor window to the front. `native` says
/// whether this process has its own window (a headless server doesn't: the caller opens one).
async fn api_shell(headers: HeaderMap, Json(a): Json<Value>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "only from this computer");
    }
    let native = match a["action"].as_str() {
        Some("focus") => crate::shell::focus(),
        _ => false,
    };
    Json(json!({"ok": true, "native": native})).into_response()
}

/// AI apps on this computer and whether MoodCut is connected to them.
async fn api_ai_clients(headers: HeaderMap) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "only from this computer");
    }
    let list = blocking(crate::clients::statuses).await;
    Json(json!({"ok": true, "clients": list, "command": crate::clients::server_command().ok()})).into_response()
}

/// One click in the editor: register (or remove) MoodCut in an AI app's settings.
async fn api_ai_install(headers: HeaderMap, Json(a): Json<Value>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "AI apps can only be connected from this computer");
    }
    let id = a["client"].as_str().unwrap_or("").to_string();
    let remove = a["remove"].as_bool().unwrap_or(false);
    let r = blocking(move || -> anyhow::Result<(String, Value)> {
        let c = crate::clients::find(&id).ok_or_else(|| anyhow::anyhow!("unknown AI app '{id}'"))?;
        let msg = crate::clients::apply(c, remove)?;
        Ok((msg, json!(crate::clients::status(c))))
    })
    .await;
    match r {
        Ok((msg, status)) => Json(json!({"ok": true, "text": msg, "client": status})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// AI services: which are connected; save, test or remove an API key. Keys are spent on the
/// person's accounts, so only from this computer (and a key never travels back out).
async fn api_ai_services(headers: HeaderMap, body: Option<Json<Value>>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "AI services can only be set up from this computer");
    }
    let a = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    match blocking(move || crate::ai::api(&a)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// AI voice (ElevenLabs): voices, cloning and speech, with the person's API key.
async fn api_voice(State(st): State<St>, headers: HeaderMap, body: Option<Json<Value>>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "AI voice can only be used from this computer");
    }
    let a = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let eng = st.eng.clone();
    match blocking(move || crate::ai::voice::api(&eng, &a)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// AI video (Runway, fal.ai): models, jobs with progress, cancel and retry.
async fn api_video(State(st): State<St>, headers: HeaderMap, body: Option<Json<Value>>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "AI video can only be used from this computer");
    }
    let a = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let eng = st.eng.clone();
    match blocking(move || crate::ai::video::api(&eng, &a)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

async fn static_file(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let file = Assets::get(path).or_else(|| if path.contains('.') { None } else { Assets::get("index.html") });
    match file {
        Some(f) => {
            let mime = mime_guess::from_path(if Assets::get(path).is_some() { path } else { "index.html" }).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, "no-cache".to_string())], f.data.into_owned()).into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn err(code: StatusCode, msg: impl ToString) -> Response {
    (code, Json(json!({"ok": false, "error": msg.to_string()}))).into_response()
}

/// What a request answers when the work it ran panicked.
trait FromPanic {
    fn from_panic(msg: String) -> Self;
}

impl<T> FromPanic for anyhow::Result<T> {
    fn from_panic(msg: String) -> Self {
        Err(anyhow::anyhow!(msg))
    }
}

/// An MCP tool result.
impl FromPanic for Value {
    fn from_panic(msg: String) -> Self {
        json!({"content": [{"type": "text", "text": msg}], "isError": true})
    }
}

/// A JSON-RPC reply.
impl FromPanic for Option<Value> {
    fn from_panic(msg: String) -> Self {
        Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32603, "message": msg}}))
    }
}

impl<T> FromPanic for Vec<T> {
    fn from_panic(_: String) -> Self {
        vec![]
    }
}

/// Runs blocking work off the async threads. A bug in it (a panic) answers the request
/// with an error instead of dropping the connection, and the editor keeps working.
async fn blocking<T: FromPanic + Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let r = tokio::task::spawn_blocking(move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))).await;
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(panic)) => T::from_panic(format!("MoodCut hit an internal error ({}). Your project is safe; the crash log in the data folder has the details", crate::engine::panic_message(&*panic))),
        Err(e) => T::from_panic(format!("MoodCut hit an internal error ({e})")),
    }
}

async fn api_state(State(st): State<St>) -> Response {
    let (p, rev, active, path) = st.eng.snapshot();
    let (dirty, undo, redo, opened, restore) = {
        let s = st.eng.st.read();
        (s.dirty, s.undo.len(), s.redo.len(), s.opened, s.restore)
    };
    let notice = st.eng.notice.lock().clone();
    // graphics: the page source stays on the server (GET /api/graphic has it); say which are out of date
    let mut pv = serde_json::to_value(&p).unwrap_or(Value::Null);
    if let Some(list) = pv.get_mut("media").and_then(|m| m.as_array_mut()) {
        for (m, media) in list.iter_mut().zip(&p.media) {
            if let (Some(g), Some(gfx)) = (m.get_mut("gfx").and_then(|g| g.as_object_mut()), &media.gfx) {
                g.remove("src");
                if gfx.is_stale(&p.brand) {
                    g.insert("stale".into(), json!(true));
                }
            }
        }
    }
    Json(json!({
        "project": pv, "rev": rev, "active": active, "path": path, "dirty": dirty,
        "undo": undo, "redo": redo, "ffmpeg": st.eng.ff.version(), "version": crate::VERSION,
        "opened": opened, "restore": restore, "notice": notice
    }))
    .into_response()
}

/// Untitled projects from earlier sessions that can be recovered (Home).
async fn api_unsaved(State(st): State<St>) -> Response {
    let eng = st.eng.clone();
    let list = blocking(move || eng.unsaved()).await;
    Json(json!({"ok": true, "unsaved": list})).into_response()
}

#[derive(Deserialize)]
struct EditReq {
    script: String,
    #[serde(default)]
    source: Option<String>,
}

async fn api_edit(State(st): State<St>, Json(r): Json<EditReq>) -> Response {
    let eng = st.eng.clone();
    let src = r.source.unwrap_or_else(|| "gui".into());
    match blocking(move || eng.edit(&r.script, &src)).await {
        Ok(o) => Json(json!({"ok": true, "log": o.log, "rev": o.rev})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

async fn api_project(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let mcp = st.mcp.clone();
    // a project handed over by a second launch (double-clicked .mcut): nobody in the
    // editor asked, so a failure must show up there by itself
    let launch = a["source"].as_str() == Some("launch");
    let r = blocking(move || mcp.call("project", &a)).await;
    let txt = r["content"][0]["text"].as_str().unwrap_or("").to_string();
    let ok = r.get("isError").is_none();
    if launch && !ok {
        *st.eng.notice.lock() = Some(txt.clone());
        st.eng.emit("notice", st.eng.st.read().rev, "project", txt.clone());
    }
    Json(json!({"ok": ok, "text": txt})).into_response()
}

#[derive(Deserialize)]
struct ImportReq {
    paths: Vec<String>,
}

async fn api_import(State(st): State<St>, Json(r): Json<ImportReq>) -> Response {
    let eng = st.eng.clone();
    match blocking(move || eng.import(&r.paths, "gui")).await {
        Ok(o) => Json(json!({"ok": true, "log": o.log, "rev": o.rev})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

#[derive(Deserialize)]
struct FrameQ {
    #[serde(default)]
    t: f64,
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    comp: Option<String>,
    #[serde(default)]
    q: Option<u8>,
    #[serde(default)]
    png: Option<bool>,
}

/// Small LRU of encoded monitor frames (about 96 MB).
#[derive(Default)]
struct FrameCache {
    map: HashMap<String, (Bytes, &'static str)>,
    order: std::collections::VecDeque<String>,
    bytes: usize,
}

impl FrameCache {
    const BUDGET: usize = 96 << 20;
    fn get(&mut self, k: &str) -> Option<(Bytes, &'static str)> {
        let v = self.map.get(k).cloned()?;
        if let Some(i) = self.order.iter().position(|x| x == k) {
            let key = self.order.remove(i).unwrap();
            self.order.push_back(key);
        }
        Some(v)
    }
    fn put(&mut self, k: String, v: (Bytes, &'static str)) {
        self.bytes += v.0.len();
        if let Some(old) = self.map.insert(k.clone(), v) {
            self.bytes -= old.0.len();
        } else {
            self.order.push_back(k);
        }
        while self.bytes > Self::BUDGET {
            let Some(old) = self.order.pop_front() else { break };
            if let Some(o) = self.map.remove(&old) {
                self.bytes -= o.0.len();
            }
        }
    }
    fn clear(&mut self) {
        *self = FrameCache::default();
    }
}

async fn api_frame(State(st): State<St>, Query(q): Query<FrameQ>) -> Response {
    let eng = st.eng.clone();
    // same revision, frame, size and proxy state = same picture
    let key = {
        let s = eng.st.read();
        let cid = q.comp.clone().unwrap_or_else(|| s.active.clone());
        let fps = s.p.comp(&cid).map(|c| c.fps).unwrap_or(30.0);
        format!("{}|{}|{cid}|{}|{}|{}|{}", s.rev, eng.proxies.generation(), (q.t * fps).round() as i64, q.w.unwrap_or(960), q.q.unwrap_or(80), q.png.unwrap_or(false))
    };
    if let Some((b, mime)) = st.frame_cache.lock().get(&key) {
        return ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store")], b).into_response();
    }
    let r = blocking(move || -> anyhow::Result<(Vec<u8>, &'static str)> {
        let pm = eng.frame(q.comp.as_deref(), q.t, q.w.unwrap_or(960), true)?;
        if q.png.unwrap_or(false) {
            Ok((encode::encode_png(&pm)?, "image/png"))
        } else {
            Ok((encode::encode_jpeg(&pm, q.q.unwrap_or(80))?, "image/jpeg"))
        }
    })
    .await;
    match r {
        Ok((b, mime)) => {
            let b = Bytes::from(b);
            st.frame_cache.lock().put(key, (b.clone(), mime));
            ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store")], b).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

#[derive(Deserialize)]
struct ThumbQ {
    media: String,
    #[serde(default)]
    t: Option<f64>,
    #[serde(default)]
    w: Option<u32>,
}

async fn api_thumb(State(st): State<St>, Query(q): Query<ThumbQ>) -> Response {
    let Some(m) = st.eng.media(&q.media) else { return err(StatusCode::NOT_FOUND, "no media") };
    let w = q.w.unwrap_or(160).clamp(16, 960);
    let t = q.t.unwrap_or_else(|| Engine::poster_time(&m));
    let key = format!("thumb|{}|{}|{}|{:.2}|{w}", m.path, m.size, m.mtime, t);
    if let Some((b, mime)) = st.cache.lock().get(&key).cloned() {
        return ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=3600")], b).into_response();
    }
    // library and timeline thumbnails (small) are kept on disk too, like Premiere's media
    // cache, so reopening a big library is instant; Source-monitor frames (any time, big) aren't
    let disk = (w <= 320).then(|| crate::config::cache_dir().join("thumbs").join(format!("{:016x}.jpg", crate::render::eval::hash_str(&key))));
    if let Some(Ok(b)) = match &disk {
        Some(d) => Some(tokio::fs::read(d).await),
        None => None,
    } {
        let mut c = st.cache.lock();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(key, (b.clone(), "image/jpeg"));
        return ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "max-age=3600")], b).into_response();
    }
    // a big library can request hundreds of thumbnails at once; decode a few at a time
    let _permit = st.thumb_slots.acquire().await;
    let eng = st.eng.clone();
    let r = blocking(move || -> anyhow::Result<Vec<u8>> {
        if m.kind == crate::model::project::MediaKind::Audio {
            anyhow::bail!("audio has no thumbnail");
        }
        let pm = eng.media_frame(&m, t, w)?;
        let pm = if m.alpha { crate::library::on_checker(&pm) } else { (*pm).clone() };
        let jpg = encode::encode_jpeg(&pm, 75)?;
        if let Some(disk) = &disk {
            if let Some(d) = disk.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(disk, &jpg);
        }
        Ok(jpg)
    })
    .await;
    match r {
        Ok(b) => {
            let mut c = st.cache.lock();
            if c.len() > 2000 {
                c.clear();
            }
            c.insert(key, (b.clone(), "image/jpeg"));
            ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "max-age=3600")], b).into_response()
        }
        Err(e) => err(StatusCode::NOT_FOUND, format!("{e:#}")),
    }
}

#[derive(Deserialize)]
struct WaveQ {
    media: String,
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    h: Option<u32>,
    /// source seconds shown (default: the whole file)
    #[serde(default)]
    from: Option<f64>,
    #[serde(default)]
    to: Option<f64>,
    #[serde(default)]
    color: Option<String>,
}

/// Waveform picture of a media file (or a part of it), drawn from its peak file.
async fn api_waveform(State(st): State<St>, Query(q): Query<WaveQ>) -> Response {
    let Some(m) = st.eng.media(&q.media) else { return err(StatusCode::NOT_FOUND, "no media") };
    if !m.has_audio {
        return err(StatusCode::NOT_FOUND, "no audio");
    }
    let (w, h) = (q.w.unwrap_or(800).clamp(16, 8192), q.h.unwrap_or(64).clamp(8, 600));
    let from = q.from.unwrap_or(0.0).max(0.0);
    let to = q.to.unwrap_or(m.dur).max(from + 1e-3);
    let color = q.color.as_deref().and_then(crate::library::hex_rgb).unwrap_or((0x9b, 0xe7, 0xc4));
    let key = format!("wave|{}|{}|{}|{w}x{h}|{from:.3}-{to:.3}|{color:?}", m.path, m.size, m.mtime);
    if let Some((b, mime)) = st.cache.lock().get(&key).cloned() {
        return ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=3600")], b).into_response();
    }
    let _permit = st.wave_slots.acquire().await;
    let eng = st.eng.clone();
    let r = blocking(move || -> anyhow::Result<Vec<u8>> {
        let peaks = eng.peaks(&m)?;
        encode::encode_png(&crate::library::draw_waveform(&peaks, from, to, w, h, color, true))
    })
    .await;
    match r {
        Ok(b) => {
            let mut c = st.cache.lock();
            if c.len() > 4000 {
                c.clear();
            }
            c.insert(key, (b.clone(), "image/png"));
            ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=3600")], b).into_response()
        }
        Err(e) => err(StatusCode::NOT_FOUND, format!("{e:#}")),
    }
}

/// Preview proxies: status, the Toggle Proxies switch, making and deleting them.
async fn api_proxy(State(st): State<St>, body: Option<Json<Value>>) -> Response {
    let a = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let eng = st.eng.clone();
    let r = blocking(move || -> anyhow::Result<Value> {
        use crate::render::proxy::Mode;
        let px = &eng.proxies;
        let (p, ..) = eng.snapshot();
        let ids: Vec<String> = match a["ids"].as_str() {
            Some(spec) if !spec.trim().is_empty() => crate::library::select_media(&p, spec)?,
            _ => vec![],
        };
        let ms: Vec<crate::model::project::Media> = ids.iter().filter_map(|i| p.media(i).cloned()).collect();
        match a["action"].as_str().unwrap_or("status") {
            "enable" => px.set_enabled(true),
            "disable" => px.set_enabled(false),
            "toggle" => px.set_enabled(!px.enabled()),
            "mode" => px.set_mode(a["mode"].as_str().and_then(Mode::parse).ok_or_else(|| anyhow::anyhow!("mode must be auto, all or off"))?),
            "create" => {
                let all: Vec<_> = if ms.is_empty() { p.media.clone() } else { ms.clone() };
                px.request(&all, true);
            }
            "delete" => {
                px.delete(if ms.is_empty() { &p.media } else { &ms });
            }
            "cancel" => px.cancel_all(),
            _ => {}
        }
        let tags: serde_json::Map<String, Value> = p.media.iter().filter_map(|m| {
            let t = px.tag(m);
            (!t.is_empty()).then(|| (m.id.clone(), json!(t)))
        }).collect();
        let busy = tags.values().any(|t| t.as_str().is_some_and(|s| s.contains('%') || s.contains("queued")));
        Ok(json!({"ok": true, "enabled": px.enabled(), "mode": px.mode().name(), "summary": px.summary(&p.media), "media": tags, "busy": busy}))
    })
    .await;
    match r {
        Ok(v) => {
            st.frame_cache.lock().clear();
            Json(v).into_response()
        }
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

#[derive(Deserialize)]
struct StreamQ {
    #[serde(default)]
    from: f64,
    #[serde(default)]
    scale: Option<f32>,
    #[serde(default)]
    comp: Option<String>,
}

async fn api_stream(State(st): State<St>, Query(q): Query<StreamQ>) -> Response {
    let (p, _, active, _) = st.eng.snapshot();
    let comp = q.comp.unwrap_or(active);
    let cancel = Arc::new(AtomicBool::new(false));
    let rx = match encode::preview_stream(st.eng.ff.clone(), p, st.eng.frames.clone(), comp, q.from.max(0.0), q.scale.unwrap_or(0.5).clamp(0.1, 1.0), cancel.clone()) {
        Ok(r) => r,
        Err(e) => return err(StatusCode::BAD_REQUEST, format!("{e:#}")),
    };
    let (tx, trx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    std::thread::spawn(move || {
        for chunk in rx {
            if tx.blocking_send(chunk).is_err() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                break;
            }
        }
    });
    let stream = futures::stream::unfold(trx, |mut r| async move { r.recv().await.map(|b| (Ok::<Bytes, std::io::Error>(Bytes::from(b)), r)) });
    ([(header::CONTENT_TYPE, "video/mp4"), (header::CACHE_CONTROL, "no-store")], Body::from_stream(stream)).into_response()
}

async fn api_render(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let s = |k: &str| a[k].as_str().map(|x| x.to_string());
    if s("action").as_deref() == Some("cancel") {
        return match st.eng.cancel_render(&s("id").unwrap_or_default()) {
            Ok(t) => Json(json!({"ok": true, "text": t})).into_response(),
            Err(e) => err(StatusCode::NOT_FOUND, format!("{e:#}")),
        };
    }
    let (t0, t1) = match s("range").filter(|r| !r.trim().is_empty()) {
        Some(r) => match st.eng.render_range(&s("comp").unwrap_or_default(), &r) {
            Ok(x) => x,
            Err(e) => return err(StatusCode::BAD_REQUEST, format!("{e:#}")),
        },
        None => (0.0, 0.0),
    };
    let opts = RenderOpts {
        comp: s("comp").unwrap_or_default(),
        t0,
        t1,
        preset: s("preset").unwrap_or_else(|| "mp4".into()),
        out: s("out").map(std::path::PathBuf::from).unwrap_or_default(),
        scale: a["scale"].as_f64().unwrap_or(1.0) as f32,
        hw: s("hw").unwrap_or_else(|| "auto".into()),
    };
    match st.eng.start_render(opts) {
        Ok(j) => Json(j.status()).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

async fn api_jobs(State(st): State<St>) -> Response {
    let jobs: Vec<Value> = st.eng.jobs.lock().iter().map(|j| j.status()).collect();
    Json(json!(jobs)).into_response()
}

async fn api_catalog() -> Response {
    use crate::model::schema;
    let pjson_one = |p: &schema::P| -> Value {
        let ty = match p.t {
            schema::T::Num => json!("num"),
            schema::T::Vec2 => json!("vec2"),
            schema::T::Color => json!("color"),
            schema::T::Str => json!("str"),
            schema::T::Bool => json!("bool"),
            schema::T::Enum(o) => json!(o),
        };
        let def = schema::default_val(p, schema::VCtx { cw: 1920.0, ch: 1080.0 });
        json!({"name": p.name, "type": ty, "def": def, "min": if p.min.is_finite() { json!(p.min) } else { Value::Null }, "max": if p.max.is_finite() { json!(p.max) } else { Value::Null }, "anim": p.anim, "desc": p.desc})
    };
    let pjson = |l: &[schema::P]| -> Vec<Value> { l.iter().map(|p| pjson_one(p)).collect() };
    let pjson_refs = |l: &[&schema::P]| -> Vec<Value> { l.iter().map(|p| pjson_one(p)).collect() };
    let fx: Vec<Value> = schema::EFFECTS.iter().map(|e| json!({"name": e.name, "cat": e.cat, "desc": e.desc, "ff": e.engine == schema::Engine::Ff, "node": schema::windowable(e), "params": pjson_refs(&schema::effect_params(e))})).collect();
    let afx: Vec<Value> = schema::AUDIO_EFFECTS.iter().map(|e| json!({"name": e.name, "desc": e.desc, "params": pjson(e.params)})).collect();
    let tr: Vec<Value> = schema::TRANSITIONS.iter().map(|t| json!({"name": t.name, "desc": t.desc, "params": pjson(t.params)})).collect();
    let anims: Vec<Value> = crate::ops::presets::LAYER_ENTER.iter().chain(crate::ops::presets::LAYER_EXIT).chain(crate::ops::presets::LAYER_LOOP).chain(crate::ops::presets::LAYER_ONESHOT).map(|(n, d)| json!({"name": n, "desc": d})).collect();
    let text_anims: Vec<Value> = crate::ops::presets::TEXT_ANIMS.iter().map(|(n, d)| json!({"name": n, "desc": d})).collect();
    let templates: Vec<Value> = crate::ops::templates::TEMPLATES.iter().map(|(n, p, d)| json!({"name": n, "params": p, "desc": d})).collect();
    let presets: Vec<Value> = encode::PRESETS.iter().map(|(n, d)| json!({"name": n, "desc": d})).collect();
    let colors: Vec<Value> = crate::ops::presets::COLOR_PRESETS.iter().map(|(n, d)| json!({"name": n, "desc": d})).collect();
    Json(json!({
        "vfx": crate::ops::vfx::VFX.iter().map(|v| json!({"name": v.name, "group": v.group, "desc": v.desc, "params": v.params, "how": v.how, "needs": match v.needs { crate::ops::vfx::Needs::Layer => "layer", crate::ops::vfx::Needs::Optional => "optional", crate::ops::vfx::Needs::Own => "none" }})).collect::<Vec<_>>(),
        "effects": fx, "audio_effects": afx, "transitions": tr, "anims": anims, "text_anims": text_anims, "templates": templates, "presets": presets, "colors": colors,
        "props": {"layer": pjson(schema::LAYER), "clip": pjson(schema::CLIP), "text": pjson(schema::TEXT), "solid": pjson(schema::SOLID), "comp": pjson(schema::NESTED), "camera": pjson(schema::CAMERA), "light": pjson(schema::LIGHT), "shape": pjson(schema::SHAPE_COMMON), "mask": pjson(schema::MASK), "animator": pjson(schema::ANIMATOR)},
        "scopes": crate::render::scopes::KINDS,
        "sfx": crate::sfx::KINDS.iter().map(|k| json!({"name": k.name, "desc": k.desc, "dur": k.dur, "sync": k.sync, "vol": k.vol})).collect::<Vec<_>>(),
        "brands": crate::ops::pro::BRAND_PRESETS.iter().map(|(n, u, v)| json!({"name": n, "use": u, "font": v[0], "weight": v[1], "primary": v[2], "accent": v[3], "text": v[4], "dark": v[5]})).collect::<Vec<_>>(),
        "shape_kinds": schema::SHAPE_KINDS.iter().map(|k| json!({"name": k, "params": pjson(schema::shape_props(k).unwrap_or(&[]))})).collect::<Vec<_>>()
    }))
    .into_response()
}

#[derive(Deserialize)]
struct FsQ {
    #[serde(default)]
    path: Option<String>,
}

async fn api_fs(State(st): State<St>, Query(q): Query<FsQ>) -> Response {
    let dir = match q.path.filter(|p| !p.is_empty()) {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            if cfg!(windows) {
                std::env::var("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_default()
            } else {
                std::env::var("HOME").map(std::path::PathBuf::from).unwrap_or_default()
            }
        }
    };
    if st.eng.check_path(&dir.to_string_lossy()).is_err() {
        return err(StatusCode::FORBIDDEN, "not allowed");
    }
    let mut entries = vec![];
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = p.is_dir();
            if is_dir || crate::engine::is_media(&p) || name.ends_with(".mcut") || name.ends_with(".cube") {
                entries.push(json!({"name": name, "path": p.to_string_lossy(), "dir": is_dir}));
            }
        }
    }
    entries.sort_by(|a, b| (!a["dir"].as_bool().unwrap_or(false), a["name"].as_str().unwrap_or("").to_lowercase()).cmp(&(!b["dir"].as_bool().unwrap_or(false), b["name"].as_str().unwrap_or("").to_lowercase())));
    let mut roots: Vec<String> = vec![];
    if cfg!(windows) {
        for d in b'C'..=b'Z' {
            let r = format!("{}:\\", d as char);
            if std::path::Path::new(&r).exists() {
                roots.push(r);
            }
        }
    } else {
        roots.push("/".into());
    }
    Json(json!({"path": dir.to_string_lossy(), "parent": dir.parent().map(|p| p.to_string_lossy().to_string()), "entries": entries, "roots": roots})).into_response()
}

#[derive(Deserialize)]
struct DialogReq {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    filter: Option<String>,
}

async fn api_dialog(Json(r): Json<DialogReq>) -> Response {
    let kind = r.kind.unwrap_or_else(|| "open".into());
    let filter = r.filter.unwrap_or_else(|| "media".into());
    match blocking(move || native_dialog(&kind, &filter)).await {
        Ok(paths) => Json(json!({"ok": true, "paths": paths})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// Native OS file dialogs without extra dependencies.
fn native_dialog(kind: &str, filter: &str) -> anyhow::Result<Vec<String>> {
    use std::process::Stdio;
    let run = |exe: &str, args: &[&str]| -> anyhow::Result<String> {
        let out = crate::render::ffmpeg::command(std::path::Path::new(exe)).args(args).stdout(Stdio::piped()).stderr(Stdio::null()).output()?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let s = if cfg!(windows) {
        let flt = match filter {
            "project" => "MoodCut project|*.mcut",
            "lut" => "LUT|*.cube",
            _ => "Media|*.mp4;*.mov;*.mkv;*.avi;*.webm;*.m4v;*.mts;*.mxf;*.gif;*.mp3;*.wav;*.aac;*.m4a;*.flac;*.ogg;*.png;*.jpg;*.jpeg;*.webp;*.svg;*.tif;*.bmp|All files|*.*",
        };
        let ps = match kind {
            "save" => format!("Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.SaveFileDialog; $f.Filter = '{flt}'; if ($f.ShowDialog() -eq 'OK') {{ $f.FileName }}"),
            "folder" => "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; if ($f.ShowDialog() -eq 'OK') { $f.SelectedPath }".to_string(),
            _ => format!("Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.OpenFileDialog; $f.Multiselect = $true; $f.Filter = '{flt}'; if ($f.ShowDialog() -eq 'OK') {{ $f.FileNames -join \"`n\" }}"),
        };
        run("powershell", &["-NoProfile", "-STA", "-Command", &ps])?
    } else if cfg!(target_os = "macos") {
        let script = match kind {
            "save" => "POSIX path of (choose file name)",
            "folder" => "POSIX path of (choose folder)",
            _ => "set fs to choose file with multiple selections allowed\nset out to \"\"\nrepeat with f in fs\nset out to out & POSIX path of f & linefeed\nend repeat\nout",
        };
        run("osascript", &["-e", script])?
    } else {
        let mut args = vec!["--file-selection"];
        match kind {
            "save" => args.push("--save"),
            "folder" => args.push("--directory"),
            _ => {
                args.push("--multiple");
                args.push("--separator=\n");
            }
        }
        run("zenity", &args)?
    };
    Ok(s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

async fn font_file(AxPath(name): AxPath<String>) -> Response {
    use crate::render::text::{INTER_BLACK, INTER_BOLD, INTER_REGULAR};
    let data: &'static [u8] = match name.as_str() {
        "Inter-Regular.otf" => INTER_REGULAR,
        "Inter-Bold.otf" => INTER_BOLD,
        "Inter-Black.otf" => INTER_BLACK,
        _ => return (StatusCode::NOT_FOUND, "no such font").into_response(),
    };
    ([(header::CONTENT_TYPE, "font/otf"), (header::CACHE_CONTROL, "max-age=31536000")], data).into_response()
}

/// Source, settings and fields of an HTML graphic, for the editor dialog and the inspector.
async fn api_graphic_get(State(st): State<St>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(id) = q.get("id").cloned() else { return err(StatusCode::BAD_REQUEST, "id required") };
    let eng = st.eng.clone();
    match blocking(move || eng.graphic_detail(&id)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

/// Builds (or rebuilds) a live preview page of a graphic and returns its URL and fields.
/// Body: the `graphic` arguments (html, id, vars, unset, size, fps, dur, alpha, at) plus
/// `token` to update the editor's current preview instead of starting another.
async fn api_graphic_preview(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let req = crate::mcp::graphic_req(&a);
    let tok = a["token"]
        .as_str()
        .filter(|t| t.len() >= 16 && t.chars().all(|c| c.is_ascii_alphanumeric()) && st.previews.lock().contains_key(*t))
        .map(String::from)
        .unwrap_or_else(random_token);
    let base = format!("/gfx-preview/{tok}");
    let eng = st.eng.clone();
    let b = base.clone();
    match blocking(move || eng.graphic_preview(&req, &b)).await {
        Ok(page) => {
            let mut map = st.previews.lock();
            // previews live while they're used: drop the idle ones, keep at most 16
            map.retain(|_, s| s.touched.elapsed() < std::time::Duration::from_secs(3 * 3600));
            while map.len() >= 16 {
                let Some(oldest) = map.iter().min_by_key(|(_, s)| s.touched).map(|(k, _)| k.clone()) else { break };
                map.remove(&oldest);
            }
            map.insert(tok.clone(), PreviewSession { page: Arc::new(page.html), dir: page.dir, media: Arc::new(page.media), touched: std::time::Instant::now() });
            let mut v = page.info;
            if let Some(o) = v.as_object_mut() {
                o.insert("ok".into(), json!(true));
                o.insert("token".into(), json!(tok));
                o.insert("url".into(), json!(format!("{base}/")));
            }
            Json(v).into_response()
        }
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// Turns the texts (and colors) of a page into fields; the result renders the same.
async fn api_graphic_editable(Json(a): Json<Value>) -> Response {
    let Some(html) = a["html"].as_str() else { return err(StatusCode::BAD_REQUEST, "html required") };
    let e = crate::gfx::fields::make_editable(html, a["texts"].as_bool().unwrap_or(true), a["colors"].as_bool().unwrap_or(true));
    let added: Vec<Value> = e.added.iter().map(|(n, k)| json!({"name": n, "type": k.as_str()})).collect();
    let mut v = crate::gfx::info_json(&e.src);
    if let Some(o) = v.as_object_mut() {
        o.insert("ok".into(), json!(true));
        o.insert("html".into(), json!(e.src));
        o.insert("added".into(), json!(added));
    }
    Json(v).into_response()
}

/// Re-renders graphics as one undo step: `ids`, or every one made with an older brand kit.
async fn api_graphic_refresh(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let ids: Option<Vec<String>> = a["ids"].as_array().map(|x| x.iter().filter_map(|v| v.as_str().map(String::from)).collect());
    let eng = st.eng.clone();
    match blocking(move || eng.refresh_graphics(ids, "gui")).await {
        Ok(text) => Json(json!({"ok": true, "text": text})).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// Headers of everything a live preview loads. `sandbox` keeps the page in an
/// opaque origin even when opened outside the editor's iframe, so its scripts
/// can't use the editor's cookie or read the API.
fn preview_headers(r: &mut Response) {
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox allow-scripts"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
}

fn preview_session(st: &AppState, tok: &str) -> Option<(Arc<String>, std::path::PathBuf, Arc<std::collections::BTreeMap<String, std::path::PathBuf>>)> {
    let mut map = st.previews.lock();
    let s = map.get_mut(tok)?;
    s.touched = std::time::Instant::now();
    Some((s.page.clone(), s.dir.clone(), s.media.clone()))
}

async fn gfx_preview_index(State(st): State<St>, AxPath(tok): AxPath<String>) -> Response {
    let mut r = match preview_session(&st, &tok) {
        Some((page, ..)) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], (*page).clone()).into_response(),
        None => (StatusCode::NOT_FOUND, "this preview has expired: close and reopen the graphic").into_response(),
    };
    preview_headers(&mut r);
    r
}

/// Fonts, library media and files next to the page, with byte ranges (video seeks).
async fn gfx_preview_file(State(st): State<St>, AxPath((tok, rest)): AxPath<(String, String)>, headers: HeaderMap) -> Response {
    let mut r = match preview_session(&st, &tok) {
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
        Some((page, ..)) if rest.is_empty() || rest == "index.html" => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], (*page).clone()).into_response(),
        Some((_, dir, media)) => {
            let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map(String::from);
            let found = tokio::task::spawn_blocking(move || -> Option<Response> {
                use crate::gfx::SiteFile;
                Some(match crate::gfx::site_file(&dir, &media, &rest)? {
                    SiteFile::Bytes(data, mime) => ranged(data.to_vec(), mime, data.len() as u64, 0, None),
                    SiteFile::File(f, mime) => read_range(&f, &mime, range.as_deref())?,
                })
            })
            .await
            .ok()
            .flatten();
            found.unwrap_or_else(|| (StatusCode::NOT_FOUND, "not found").into_response())
        }
    };
    preview_headers(&mut r);
    r
}

/// The bytes of a `bytes=a-b` range of `len`: (start, end exclusive). Open ranges are
/// served in chunks so a long video never has to be read at once.
fn byte_range(range: Option<&str>, len: u64) -> Option<(u64, u64)> {
    let r = range?.trim().strip_prefix("bytes=")?;
    let (a, b) = r.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        (len.saturating_sub(n), len)
    } else {
        let s: u64 = a.parse().ok()?;
        let e = if b.is_empty() { (s + (8 << 20)).min(len) } else { (b.parse::<u64>().ok()? + 1).min(len) };
        (s, e)
    };
    (start < end || (start == 0 && len == 0)).then_some((start, end))
}

fn ranged(body: Vec<u8>, mime: &str, len: u64, start: u64, range: Option<&str>) -> Response {
    let mut r = if range.is_some() {
        let end = start + body.len() as u64;
        let mut r = (StatusCode::PARTIAL_CONTENT, body).into_response();
        if let Ok(v) = HeaderValue::from_str(&format!("bytes {start}-{}/{len}", end.saturating_sub(1))) {
            r.headers_mut().insert(header::CONTENT_RANGE, v);
        }
        r
    } else {
        body.into_response()
    };
    if let Ok(v) = HeaderValue::from_str(mime) {
        r.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    r.headers_mut().insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    r
}

fn read_range(f: &std::path::Path, mime: &str, range: Option<&str>) -> Option<Response> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(f).ok()?;
    let len = file.metadata().ok()?.len();
    match byte_range(range, len) {
        Some((start, end)) => {
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut buf = vec![0u8; (end - start) as usize];
            file.read_exact(&mut buf).ok()?;
            Some(ranged(buf, mime, len, start, range))
        }
        None if range.is_some() => {
            let mut r = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            if let Ok(v) = HeaderValue::from_str(&format!("bytes */{len}")) {
                r.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            Some(r)
        }
        None => {
            let mut buf = Vec::with_capacity(len as usize);
            file.read_to_end(&mut buf).ok()?;
            Some(ranged(buf, mime, len, 0, None))
        }
    }
}

/// Renders an HTML graphic (same arguments as the MCP `graphic` tool).
async fn api_graphic(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let eng = st.eng.clone();
    let req = crate::mcp::graphic_req(&a);
    match blocking(move || eng.graphic(req, "gui")).await {
        Ok(o) => {
            use base64::Engine as _;
            let sheet = o.sheet.map(|j| format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(j)));
            Json(json!({"ok": true, "id": o.id, "text": o.text, "sheet": sheet})).into_response()
        }
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// Starts/stops/reports the public web link (local requests only).
/// One-click FFmpeg install from the editor (portable build into the data
/// folder); the engine switches to it as soon as it's unpacked.
async fn api_setup_ffmpeg(State(st): State<St>, headers: HeaderMap, Json(a): Json<Value>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "FFmpeg can only be installed from this computer");
    }
    if a["action"].as_str() == Some("start") && !st.eng.ff.available() {
        let mut g = st.ff_setup.lock();
        if !g.0 {
            *g = (true, "starting".into(), None);
            let (state, eng, st2) = (st.ff_setup.clone(), st.eng.clone(), st.clone());
            std::thread::spawn(move || {
                let r = crate::setup::install_ffmpeg(&|m: String| state.lock().1 = m);
                let mut g = state.lock();
                g.0 = false;
                match r {
                    Ok(_) if eng.ff.reload() => {
                        g.1 = format!("FFmpeg {} ready", eng.ff.version());
                        st2.cache.lock().clear();
                        st2.frame_cache.lock().clear();
                        eng.emit("setup", eng.st.read().rev, "setup", g.1.clone());
                    }
                    Ok(_) => g.2 = Some("FFmpeg was installed but couldn't be started".into()),
                    Err(e) => g.2 = Some(format!("{e:#}")),
                }
            });
        }
    }
    let g = st.ff_setup.lock();
    Json(json!({"ok": true, "installed": st.eng.ff.available(), "version": st.eng.ff.version(), "running": g.0, "status": g.1, "error": g.2})).into_response()
}

async fn api_tunnel(State(st): State<St>, headers: HeaderMap, Json(a): Json<Value>) -> Response {
    if is_remote(&headers) {
        return err(StatusCode::FORBIDDEN, "the web link can only be managed from this computer");
    }
    let action = a["action"].as_str().unwrap_or("status").to_string();
    let st2 = st.clone();
    let r = blocking(move || -> anyhow::Result<Value> {
        if action == "stop" {
            *st2.tunnel.lock() = None;
            *st2.public_url.write() = None;
            return Ok(json!({"ok": true, "running": false}));
        }
        if action == "url" {
            // your own public address (named tunnel, Tailscale Funnel, reverse proxy)
            let u = a["url"].as_str().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| u.starts_with("https://") || u.starts_with("http://")).ok_or_else(|| anyhow::anyhow!("url must start with https://"))?;
            if st2.remote_token.read().is_none() {
                *st2.remote_token.write() = Some(crate::tunnel::persistent_token());
            }
            *st2.tunnel.lock() = None;
            *st2.public_url.write() = Some(u);
        }
        if action == "start" {
            let running = st2.tunnel.lock().as_mut().map(|t| t.running()).unwrap_or(false);
            if !running {
                if st2.remote_token.read().is_none() {
                    *st2.remote_token.write() = Some(crate::tunnel::persistent_token());
                }
                let t = crate::tunnel::start(st2.port)?;
                *st2.tunnel.lock() = Some(t);
            }
        }
        let mut g = st2.tunnel.lock();
        let mut live = None;
        if let Some(t) = g.as_mut() {
            if t.running() {
                live = Some(t.url.clone());
            }
        }
        drop(g);
        let url = live.or_else(|| st2.public_url.read().clone());
        let tok = st2.remote_token.read().clone();
        let connector = match (&url, &tok) {
            (Some(u), Some(t)) => Some(crate::tunnel::connector_url(u, t)),
            _ => None,
        };
        Ok(json!({"ok": true, "running": url.is_some(), "url": url, "connector": connector}))
    })
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => Json(json!({"ok": false, "error": format!("{e:#}")})).into_response(),
    }
}

/// Runs the edit quality check (same arguments as the MCP `check` tool).
#[derive(Deserialize)]
struct ScopeQ {
    #[serde(default)]
    t: f64,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    comp: Option<String>,
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    h: Option<u32>,
    /// matte | overlay with id=<layer>.<mask>; points with id=<camera-tracked clip>
    #[serde(default)]
    view: Option<String>,
    #[serde(default)]
    id: Option<String>,
    /// audio scopes: master, a track, a bus or a clip
    #[serde(default)]
    target: Option<String>,
}

/// Lumetri scopes for the editor: a JPEG data URL plus the exposure summary.
async fn api_scope(State(st): State<St>, Query(q): Query<ScopeQ>) -> Response {
    let eng = st.eng.clone();
    let r = blocking(move || -> anyhow::Result<(Vec<u8>, String)> {
        let kind = q.kind.unwrap_or_else(|| "waveform".into());
        let w = q.w.unwrap_or(384).clamp(96, 1600);
        let h = q.h.unwrap_or(if kind == "vectorscope" { w } else { w * 9 / 16 }).clamp(96, 1600);
        if let (Some(v), Some(id)) = (q.view.as_deref(), q.id.as_deref()) {
            let (pm, text) = if v == "points" { eng.points_view(q.comp.as_deref(), q.t, w.max(640), id)? } else { eng.matte_view(q.comp.as_deref(), q.t, w.max(320), id, v == "overlay")? };
            return Ok((encode::encode_jpeg(&pm, 85)?, text));
        }
        if crate::render::audio_scope::KINDS.contains(&kind.as_str()) {
            let (pm, text) = eng.audio_scope(q.comp.as_deref(), &kind, q.target.as_deref(), None, w)?;
            return Ok((encode::encode_jpeg(&pm, 85)?, text));
        }
        let (pm, text) = eng.scope(q.comp.as_deref(), q.t, &kind, w, h)?;
        Ok((encode::encode_jpeg(&pm, 85)?, text))
    })
    .await;
    match r {
        Ok((jpg, text)) => {
            use base64::Engine as _;
            Json(json!({"ok": true, "img": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&jpg)), "text": text})).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

/// Undo labels (newest first) and redo labels (next first) for the History panel.
async fn api_history(State(st): State<St>) -> Response {
    let (undo, redo) = st.eng.history_both(100);
    Json(json!({"undo": undo, "redo": redo})).into_response()
}

#[derive(Deserialize)]
struct LayerQ {
    id: String,
    #[serde(default)]
    t: f64,
}

/// On-screen corners and anchor of a layer (comp px) for the monitor's transform overlay.
async fn api_layer(State(st): State<St>, Query(q): Query<LayerQ>) -> Response {
    let (p, ..) = st.eng.snapshot();
    let Some((ci, ti, ii)) = p.locate(&q.id) else { return err(StatusCode::NOT_FOUND, format!("no item {}", q.id)) };
    let c = &p.comps[ci];
    let it = &c.tracks[ti].items[ii];
    Json(json!({"ok": true, "comp": c.id, "geom": crate::render::comp::layer_geom(&p, c, it, q.t)})).into_response()
}

async fn api_check(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let mcp = st.mcp.clone();
    let r = blocking(move || mcp.call("check", &a)).await;
    let mut text = String::new();
    let mut sheet = None;
    for c in r["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("image") => sheet = c["data"].as_str().map(|d| format!("data:image/jpeg;base64,{d}")),
            _ => text = c["text"].as_str().unwrap_or("").to_string(),
        }
    }
    Json(json!({"ok": r.get("isError").is_none(), "text": text, "sheet": sheet})).into_response()
}

/// Shows a rendered file in the OS file manager.
async fn api_reveal(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let Some(path) = a["path"].as_str().map(|s| s.to_string()) else { return err(StatusCode::BAD_REQUEST, "path required") };
    if st.eng.check_path(&path).is_err() {
        return err(StatusCode::FORBIDDEN, "not allowed");
    }
    let p = std::path::PathBuf::from(&path);
    let r = if cfg!(windows) {
        crate::render::ffmpeg::command(std::path::Path::new("explorer")).arg(format!("/select,{}", path)).spawn()
    } else if cfg!(target_os = "macos") {
        crate::render::ffmpeg::command(std::path::Path::new("open")).args(["-R", &path]).spawn()
    } else {
        crate::render::ffmpeg::command(std::path::Path::new("xdg-open")).arg(p.parent().unwrap_or(&p)).spawn()
    };
    match r {
        Ok(_) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_log(State(st): State<St>) -> Response {
    let l: Vec<_> = st.eng.log.lock().iter().rev().take(100).cloned().collect();
    Json(json!(l)).into_response()
}

async fn api_analyze(State(st): State<St>, Json(a): Json<Value>) -> Response {
    let mcp = st.mcp.clone();
    let r = blocking(move || mcp.call("analyze", &a)).await;
    Json(json!({"ok": r.get("isError").is_none(), "text": r["content"][0]["text"]})).into_response()
}

async fn api_ws(State(st): State<St>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |sock| ws_loop(st, sock))
}

async fn ws_loop(st: St, mut sock: WebSocket) {
    let mut rx = st.eng.events.subscribe();
    let hello = json!({"kind": "hello", "rev": st.eng.st.read().rev});
    if sock.send(Message::Text(hello.to_string().into())).await.is_err() {
        return;
    }
    // the editor's selection and playhead count only while its socket is open
    st.eng.gui_clients.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ws_events(&st, &mut sock, &mut rx).await;
    if st.eng.gui_clients.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) == 1 {
        st.eng.set_ui(Default::default());
    }
}

async fn ws_events(st: &St, sock: &mut WebSocket, rx: &mut tokio::sync::broadcast::Receiver<crate::engine::Event>) {
    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Ok(e) => {
                        let txt = serde_json::to_string(&e).unwrap_or_default();
                        if sock.send(Message::Text(txt.into())).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            msg = sock.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&t) {
                            if v["kind"] == "ui" {
                                if let Ok(ui) = serde_json::from_value::<crate::ops::Ui>(v["ui"].clone()) {
                                    st.eng.set_ui(ui);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------- MCP over HTTP

async fn mcp_handle(st: St, headers: HeaderMap, body: String) -> Response {
    let msg: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}))).into_response(),
    };
    let is_init = msg["method"] == "initialize";
    let mcp = st.mcp.clone();
    let resp = blocking(move || mcp.handle(&msg)).await;
    let session = if is_init { random_token() } else { headers.get("mcp-session-id").and_then(|v| v.to_str().ok()).unwrap_or("").to_string() };
    match resp {
        None => {
            let mut r = StatusCode::ACCEPTED.into_response();
            if let Ok(v) = HeaderValue::from_str(&session) {
                if !session.is_empty() {
                    r.headers_mut().insert("mcp-session-id", v);
                }
            }
            r
        }
        Some(v) => {
            let mut r = Json(v).into_response();
            if !session.is_empty() {
                if let Ok(h) = HeaderValue::from_str(&session) {
                    r.headers_mut().insert("mcp-session-id", h);
                }
            }
            r
        }
    }
}

async fn mcp_post(State(st): State<St>, headers: HeaderMap, body: String) -> Response {
    mcp_handle(st, headers, body).await
}

async fn mcp_post_tok(State(st): State<St>, AxPath(_tok): AxPath<String>, headers: HeaderMap, body: String) -> Response {
    mcp_handle(st, headers, body).await
}

async fn mcp_get() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST, DELETE")], "SSE stream not offered; POST JSON-RPC to this endpoint").into_response()
}

async fn mcp_delete() -> Response {
    StatusCode::OK.into_response()
}

/// Opens the GUI in a chromeless app window (Edge/Chrome --app), falling back to the default browser.
pub fn open_window(url: &str) {
    use std::process::Stdio;
    let try_run = |exe: &str, args: &[&str]| -> bool {
        crate::render::ffmpeg::command(std::path::Path::new(exe)).args(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
    };
    let app = format!("--app={url}");
    if cfg!(windows) {
        let mut cands: Vec<String> = vec![];
        for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Ok(b) = std::env::var(base) {
                cands.push(format!("{b}\\Microsoft\\Edge\\Application\\msedge.exe"));
                cands.push(format!("{b}\\Google\\Chrome\\Application\\chrome.exe"));
            }
        }
        for c in cands {
            if std::path::Path::new(&c).exists() && try_run(&c, &[&app, "--window-size=1600,960"]) {
                return;
            }
        }
        let _ = try_run("cmd", &["/C", "start", "", url]);
    } else if cfg!(target_os = "macos") {
        if !try_run("open", &["-na", "Google Chrome", "--args", &app]) {
            let _ = try_run("open", &[url]);
        }
    } else {
        for b in ["chromium", "chromium-browser", "google-chrome", "microsoft-edge"] {
            if try_run(b, &[&app]) {
                return;
            }
        }
        let _ = try_run("xdg-open", &[url]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_cache_keeps_recent_frames_within_its_budget() {
        let mut c = FrameCache::default();
        let mb = Bytes::from(vec![0u8; 1 << 20]);
        for i in 0..200 {
            c.put(format!("f{i}"), (mb.clone(), "image/jpeg"));
            if i == 10 {
                // touching an old frame keeps it
                assert!(c.get("f0").is_some());
            }
        }
        assert!(c.bytes <= FrameCache::BUDGET);
        assert!(c.get("f199").is_some(), "newest kept");
        assert!(c.get("f1").is_none(), "oldest evicted");
        c.clear();
        assert_eq!(c.bytes, 0);
    }

    #[test]
    fn preview_byte_ranges() {
        assert_eq!(byte_range(Some("bytes=0-99"), 1000), Some((0, 100)));
        assert_eq!(byte_range(Some("bytes=900-"), 1000), Some((900, 1000)));
        assert_eq!(byte_range(Some("bytes=0-"), 100 << 20), Some((0, 8 << 20)), "open ranges come in chunks");
        assert_eq!(byte_range(Some("bytes=-100"), 1000), Some((900, 1000)));
        assert_eq!(byte_range(Some("bytes=0-5000"), 1000), Some((0, 1000)));
        assert_eq!(byte_range(Some("bytes=2000-"), 1000), None);
        assert_eq!(byte_range(None, 1000), None);
    }

    #[test]
    fn only_listed_local_browser_tools_may_call_mcp() {
        assert!(allowed_tool_origin("http://localhost:6274"));
        assert!(allowed_tool_origin("http://127.0.0.1:6274/"));
        // an HTML graphic's throwaway page, other local pages and websites are refused
        assert!(!allowed_tool_origin("http://127.0.0.1:53211"));
        assert!(!allowed_tool_origin("http://localhost:3000"));
        assert!(!allowed_tool_origin("https://evil.example:6274"));
    }

    #[test]
    fn local_and_remote_hosts() {
        assert!(local_host("127.0.0.1:7878") && local_host("localhost") && local_host("[::1]:7878"));
        assert!(!local_host("quiet-river.trycloudflare.com") && !local_host("192.168.1.5:7878"));
    }
}
