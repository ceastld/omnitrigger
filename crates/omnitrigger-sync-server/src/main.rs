mod alinko;
mod store;

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Form, Json, Router,
};
use omnitrigger_sync::{Commit, PairRequest, MAX_BODY_BYTES};
use serde::Deserialize;
use std::{net::SocketAddr, path::PathBuf, sync::Arc};
use store::{Error, Store};
use tokio::sync::Semaphore;
use uuid::Uuid;

#[derive(Clone)]
struct Service {
    store: Arc<Store>,
    alinko: Option<Arc<alinko::Alinko>>,
    allow_registration: bool,
    login_workers: Arc<Semaphore>,
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, text) = match self {
            Self::Invalid => (StatusCode::BAD_REQUEST, "请求内容无效。"),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "登录信息无效或会话已到期。"),
            Self::WrongPin => (StatusCode::BAD_REQUEST, "配对码不正确。"),
            Self::Expired => (StatusCode::GONE, "配对请求已到期或已使用。"),
            Self::Busy => (StatusCode::TOO_MANY_REQUESTS, "请求过多，请稍后重新连接。"),
            Self::Taken => (StatusCode::CONFLICT, "账号名已存在。"),
            Self::Unavailable => (StatusCode::INTERNAL_SERVER_ERROR, "同步服务暂不可用。"),
        };
        (status, text).into_response()
    }
}

fn router(service: Service) -> Router {
    let login = if service.alinko.is_some() {
        Router::new()
            .route("/pair/{code}", get(alinko::start))
            .route("/callback", get(alinko::callback))
            .route("/approve", post(alinko::approve))
            .route("/v1/desktop", post(alinko::create_desktop))
            .route("/desktop/{launch}", get(alinko::start_desktop))
            .route("/v1/desktop/complete", post(alinko::complete_desktop))
    } else {
        Router::new().route("/pair/{code}", get(pair_page).post(approve_pair))
    };
    login
        .route("/v1/pair", post(create_pair))
        .route("/v1/session", get(current_account).delete(sign_out))
        .route("/v1/workspace", get(workspace).put(commit_workspace))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(service)
}

async fn database<T: Send + 'static>(
    service: Service,
    operation: impl FnOnce(&Store) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(move || operation(&service.store))
        .await
        .map_err(|_| Error::Unavailable)?
}

async fn create_pair(
    State(service): State<Service>,
    Json(input): Json<PairRequest>,
) -> Result<impl IntoResponse, Error> {
    database(service, move |store| store.create_pair(&input.token_hash))
        .await
        .map(Json)
}

fn credentials(headers: &HeaderMap) -> Result<String, Error> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(store::token_hash)
        .ok_or(Error::Unauthorized)
}

async fn current_account(
    State(service): State<Service>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let hash = credentials(&headers)?;
    database(service, move |store| store.account(&hash))
        .await
        .map(Json)
}

async fn sign_out(
    State(service): State<Service>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let hash = credentials(&headers)?;
    database(service, move |store| store.revoke(&hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn workspace(
    State(service): State<Service>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let hash = credentials(&headers)?;
    database(service, move |store| store.workspace(&hash))
        .await
        .map(Json)
}

async fn commit_workspace(
    State(service): State<Service>,
    headers: HeaderMap,
    Json(input): Json<Commit>,
) -> Result<impl IntoResponse, Error> {
    let hash = credentials(&headers)?;
    let (applied, snapshot) = database(service, move |store| store.commit(&hash, input)).await?;
    Ok((
        if applied {
            StatusCode::OK
        } else {
            StatusCode::CONFLICT
        },
        Json(snapshot),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum PairAction {
    Login,
    Register,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairForm {
    account: String,
    password: String,
    operation: PairAction,
}

fn page(contents: String) -> Response {
    let html = Html(format!(
        "<!doctype html><html lang=zh-CN><meta charset=utf-8>
         <meta name=viewport content='width=device-width, initial-scale=1'>
         <title>OmniTrigger 账号连接</title>
         <style>html{{color-scheme:light dark}}body{{font:16px system-ui;margin:10vh auto;padding:0 24px;max-width:420px}}
         label{{display:block;margin:16px 0}}input{{box-sizing:border-box;width:100%;padding:10px}}
         button{{padding:9px 16px;margin-right:8px}}</style>
         <main>{contents}</main></html>"
    ));
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        html,
    )
        .into_response()
}

fn pair_form(registration: bool, note: &str) -> Response {
    let register = if registration {
        "<button name=operation value=register>注册并连接</button>"
    } else {
        ""
    };
    page(format!(
        "<h1>连接 OmniTrigger</h1><p>{note}</p>
         <form method=post><label>账号<input name=account maxlength=32 required autocomplete=username></label>
         <label>密码<input name=password type=password maxlength=256 required autocomplete=current-password></label>
         <button name=operation value=login>登录并连接</button>{register}</form>"
    ))
}

async fn pair_page(
    State(service): State<Service>,
    Path(code): Path<Uuid>,
) -> Result<Response, Error> {
    let registration = service.allow_registration;
    database(service, move |store| store.check_pair(code)).await?;
    Ok(pair_form(
        registration,
        "登录后，此设备可同步你的设置和触发器。",
    ))
}

async fn approve_pair(
    State(service): State<Service>,
    Path(code): Path<Uuid>,
    Form(form): Form<PairForm>,
) -> Result<Response, Error> {
    let registration = service.allow_registration;
    let register = matches!(form.operation, PairAction::Register);
    if register && !registration {
        return Err(Error::Invalid);
    }
    let permit = service
        .login_workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::Busy)?;
    let outcome = database(service, move |store| {
        let _permit = permit;
        store.approve(code, &form.account, &form.password, register)
    })
    .await;
    match outcome {
        Ok(()) => Ok(page("<h1>已连接</h1><p>可以返回 OmniTrigger。</p>".into())),
        Err(Error::Invalid) => Ok(pair_form(
            registration,
            "账号需使用 3–32 个英文字母、数字、点、横线或下划线，注册密码至少 14 个字符。",
        )),
        Err(Error::Unauthorized) => Ok(pair_form(registration, "账号或密码有误。")),
        Err(Error::Taken) => Ok(pair_form(registration, "该账号已存在，请登录。")),
        Err(error) => Err(error),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("用法：omnitrigger-sync-server <数据库路径> [端口]")?;
    let port = arguments
        .next()
        .map(|value| value.to_string_lossy().parse::<u16>())
        .transpose()?
        .unwrap_or(8787);
    if arguments.next().is_some() {
        return Err("参数过多".into());
    }
    let service = Service {
        store: Arc::new(Store::open(&path)?),
        alinko: alinko::Alinko::configured()?.map(Arc::new),
        login_workers: Arc::new(Semaphore::new(4)),
        allow_registration: std::env::var_os("OMNITRIGGER_SYNC_REGISTRATION")
            .is_some_and(|value| value == "1"),
    };
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
    println!("OmniTrigger 同步服务正在监听 {}", listener.local_addr()?);
    axum::serve(listener, router(service)).await?;
    Ok(())
}
