//! 账号中心签发身份，桌面仍只持有 OmniTrigger 单设备会话。
mod oidc;

use crate::{credentials, database, page, store::AlinkoProof, Error, Service};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Redirect, Response},
    Form, Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use omnitrigger_sync::{
    desktop_callback_path, DesktopGrant, DesktopLogin, DesktopTicket, PAIR_SECONDS,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const COOKIE: &str = "__Host-OmniTrigger";
const MAX_FLOWS: usize = 512;

pub(super) struct Alinko {
    client: oidc::Client,
    pending: Mutex<HashMap<String, Flow>>,
}

struct Flow {
    pair: Uuid,
    browser: Option<String>,
    expires: Instant,
    step: Step,
}

enum Step {
    Launch(u16),
    Login {
        verifier: String,
        nonce: String,
        port: Option<u16>,
    },
    Confirm(oidc::Identity),
    Grant(oidc::Identity),
}

fn random() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

impl Alinko {
    pub fn configured() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Some(path) = std::env::var_os("OMNITRIGGER_ALINKO_CREDENTIALS") else {
            return Ok(None);
        };
        let client = oidc::Client::load(&std::fs::read(path)?)?;
        Ok(Some(Self {
            client,
            pending: Mutex::default(),
        }))
    }

    fn save(&self, flow: Flow) -> Result<String, Error> {
        let key = random()?;
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let now = Instant::now();
        pending.retain(|_, entry| entry.expires > now);
        if flow.expires <= now {
            return Err(Error::Expired);
        }
        if pending.len() >= MAX_FLOWS {
            return Err(Error::Busy);
        }
        pending.insert(key.clone(), flow);
        Ok(key)
    }

    // 每步单独的随机 state，必须匹配发起登录的浏览器。在网络请求前消费。
    fn take(&self, headers: &HeaderMap, state: &str) -> Result<Flow, Error> {
        let browser = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|cookies| {
                cookies.split(';').find_map(|cookie| {
                    let (key, value) = cookie.trim().split_once('=')?;
                    (key == COOKIE).then_some(value)
                })
            })
            .ok_or(Error::Expired)?;
        self.take_if(state, |flow| flow.browser.as_deref() == Some(browser))
    }

    fn take_if(&self, state: &str, accepts: impl FnOnce(&Flow) -> bool) -> Result<Flow, Error> {
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let flow = pending.get(state).ok_or(Error::Expired)?;
        if !accepts(flow) || Instant::now() >= flow.expires {
            return Err(Error::Expired);
        }
        pending.remove(state).ok_or(Error::Expired)
    }
}

pub(super) async fn start(
    State(service): State<Service>,
    Path(pair): Path<Uuid>,
) -> Result<Response, Error> {
    start_login(service, pair, None).await
}

pub(super) async fn create_desktop(
    State(service): State<Service>,
    Json(input): Json<DesktopLogin>,
) -> Result<impl IntoResponse, Error> {
    if input.port < 1024 {
        return Err(Error::Invalid);
    }
    let alinko = service.alinko.clone().ok_or(Error::Unavailable)?;
    let pair = database(service, move |store| store.create_pair(&input.token_hash))
        .await?
        .code;
    let launch = alinko.save(Flow {
        pair,
        browser: None,
        expires: Instant::now() + Duration::from_secs(PAIR_SECONDS),
        step: Step::Launch(input.port),
    })?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(DesktopTicket { pair, launch }),
    ))
}

pub(super) async fn start_desktop(
    State(service): State<Service>,
    Path(launch): Path<String>,
) -> Result<Response, Error> {
    // 允许从设置页再次打开。浏览器不能指定端口、回调地址或设备标识。
    let (pair, port) = {
        let alinko = service.alinko.as_ref().ok_or(Error::Unavailable)?;
        let pending = alinko.pending.lock().map_err(|_| Error::Unavailable)?;
        let flow = pending
            .get(&launch)
            .filter(|flow| flow.expires > Instant::now())
            .ok_or(Error::Expired)?;
        let Step::Launch(port) = flow.step else {
            return Err(Error::Invalid);
        };
        (flow.pair, port)
    };
    start_login(service, pair, Some(port)).await
}

async fn start_login(service: Service, pair: Uuid, port: Option<u16>) -> Result<Response, Error> {
    let alinko = service.alinko.clone().ok_or(Error::Unavailable)?;
    database(service, move |store| store.check_pair(pair)).await?;
    let (browser, verifier, nonce) = (random()?, random()?, random()?);
    let state = alinko.save(Flow {
        pair,
        browser: Some(browser.clone()),
        expires: Instant::now() + Duration::from_secs(PAIR_SECONDS),
        step: Step::Login {
            verifier: verifier.clone(),
            nonce: nonce.clone(),
            port,
        },
    })?;
    let url = alinko.client.authorization_url(&state, &nonce, &verifier);
    let cookie = format!(
        "{COOKIE}={browser}; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age={PAIR_SECONDS}"
    );
    Ok((
        [
            (header::SET_COOKIE, cookie),
            (header::CACHE_CONTROL, "no-store".into()),
            (header::REFERRER_POLICY, "no-referrer".into()),
        ],
        Redirect::to(url.as_str()),
    )
        .into_response())
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: String,
    code: Option<String>,
}

pub(super) async fn callback(
    State(service): State<Service>,
    headers: HeaderMap,
    Query(params): Query<Callback>,
) -> Result<Response, Error> {
    let alinko = service.alinko.clone().ok_or(Error::Unavailable)?;
    let flow = alinko.take(&headers, &params.state)?;
    let Step::Login {
        verifier,
        nonce,
        port,
    } = flow.step
    else {
        return Err(Error::Invalid);
    };
    let Some(code) = params.code else {
        return Ok(page(
            "<h1>未完成授权</h1><p>请返回 OmniTrigger 重新登录。</p>".into(),
        ));
    };
    let permit = service
        .login_workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Error::Busy)?;
    let provider = alinko.clone();
    let pair = flow.pair;
    let identity = database(service, move |store| {
        let _permit = permit;
        store.check_pair(pair)?;
        provider.client.exchange(&code, &verifier, &nonce)
    })
    .await?;
    if let Some(port) = port {
        return handoff(&alinko, pair, port, flow.expires, identity);
    }
    confirmation(
        &alinko,
        Flow {
            step: Step::Confirm(identity),
            ..flow
        },
        "",
    )
}

fn clear_cookie() -> HeaderValue {
    HeaderValue::from_static(
        "__Host-OmniTrigger=; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age=0",
    )
}

/// 浏览器授权完成后只发一次性凭据。只有本机收到回调且持有设备密钥，才能换取会话。
fn handoff(
    alinko: &Alinko,
    pair: Uuid,
    port: u16,
    expires: Instant,
    identity: oidc::Identity,
) -> Result<Response, Error> {
    let code = alinko.save(Flow {
        pair,
        browser: None,
        expires: expires.min(Instant::now() + Duration::from_secs(90)),
        step: Step::Grant(identity),
    })?;
    let path = desktop_callback_path(pair);
    let url = format!("http://127.0.0.1:{port}{path}?code={code}");
    Ok((
        [
            (header::SET_COOKIE, clear_cookie()),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ),
        ],
        Redirect::to(&url),
    )
        .into_response())
}

pub(super) async fn complete_desktop(
    State(service): State<Service>,
    headers: HeaderMap,
    Json(grant): Json<DesktopGrant>,
) -> Result<impl IntoResponse, Error> {
    let hash = credentials(&headers)?;
    let alinko = service.alinko.as_ref().ok_or(Error::Unavailable)?;
    let flow = alinko.take_if(&grant.code, |flow| {
        flow.pair == grant.pair && matches!(flow.step, Step::Grant(_))
    })?;
    let Step::Grant(identity) = flow.step else {
        return Err(Error::Invalid);
    };
    let account = database(service, move |store| {
        store.approve_alinko(
            grant.pair,
            &identity.subject,
            &identity.name,
            AlinkoProof::DeviceHash(&hash),
        )?;
        store.account(&hash)
    })
    .await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(account)))
}

fn confirmation(alinko: &Alinko, flow: Flow, note: &str) -> Result<Response, Error> {
    let Step::Confirm(identity) = &flow.step else {
        return Err(Error::Invalid);
    };
    let name = identity
        .name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let state = alinko.save(flow)?;
    Ok(page(format!(
        "<h1>连接 OmniTrigger</h1><p>Alinko 账号 · <bdi>{name}</bdi></p>
        <p>仅连接你正在使用的设备。连接后，该设备可读写此账号的同步配置。</p>
        <form method=post action='/omnitrigger/approve'>
        <input type=hidden name=state value='{state}'>
        <label>输入 OmniTrigger 设置页显示的 6 位配对码
        <input name=pin inputmode=numeric autocomplete=off pattern='[0-9]{{6}}' maxlength=6 required autofocus></label>
        <p role=alert>{note}</p><button type=submit>确认连接</button></form>"
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Approval {
    state: String,
    pin: String,
}

pub(super) async fn approve(
    State(service): State<Service>,
    headers: HeaderMap,
    Form(form): Form<Approval>,
) -> Result<Response, Error> {
    let alinko = service.alinko.clone().ok_or(Error::Unavailable)?;
    let flow = alinko.take(&headers, &form.state)?;
    let Step::Confirm(identity) = &flow.step else {
        return Err(Error::Invalid);
    };
    let identity = identity.clone();
    let pair = flow.pair;
    match database(service, move |store| {
        store.approve_alinko(
            pair,
            &identity.subject,
            &identity.name,
            AlinkoProof::LegacyPin(&form.pin),
        )
    })
    .await
    {
        Ok(()) => {
            let mut result = page("<h1>已连接 Alinko</h1><p>请返回 OmniTrigger，在设置中开启同步。现在可以关闭此页。</p>".into());
            result
                .headers_mut()
                .insert(header::SET_COOKIE, clear_cookie());
            Ok(result)
        }
        Err(Error::WrongPin) => confirmation(&alinko, flow, "配对码不正确，请重新输入。"),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use axum::http::StatusCode;
    use std::sync::Arc;

    fn service() -> Service {
        Service {
            store: Arc::new(Store::open(std::path::Path::new(":memory:")).unwrap()),
            alinko: Some(Arc::new(Alinko {
                client: oidc::Client::load(br#"{"client_id":"id","client_secret":"test"}"#)
                    .unwrap(),
                pending: Mutex::default(),
            })),
            allow_registration: false,
            login_workers: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    fn device(n: u8) -> (HeaderMap, String) {
        let token = URL_SAFE_NO_PAD.encode([n; 32]);
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        (headers, crate::store::token_hash(&token).unwrap())
    }

    fn grant(service: &Service, pair: Uuid) -> DesktopGrant {
        let response = handoff(
            service.alinko.as_ref().unwrap(),
            pair,
            54321,
            Instant::now() + Duration::from_secs(PAIR_SECONDS),
            oidc::Identity {
                subject: "subject".into(),
                name: "example".into(),
            },
        )
        .unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        let code = location
            .strip_prefix(&format!(
                "http://127.0.0.1:54321/omnitrigger/login/{pair}?code="
            ))
            .unwrap();
        assert!(omnitrigger_sync::valid_login_code(code));
        DesktopGrant {
            pair,
            code: code.to_string(),
        }
    }

    #[tokio::test]
    async fn desktop_login_uses_registered_port_and_requires_both_halves_once() {
        let service = service();
        let (headers, hash) = device(3);
        let request = DesktopLogin {
            token_hash: hash.clone(),
            port: 54321,
        };
        let ticket = create_desktop(State(service.clone()), Json(request))
            .await
            .unwrap()
            .into_response();
        let ticket: DesktopTicket = serde_json::from_slice(
            &axum::body::to_bytes(ticket.into_body(), 4096)
                .await
                .unwrap(),
        )
        .unwrap();
        let start = start_desktop(State(service.clone()), Path(ticket.launch))
            .await
            .unwrap();
        let url = url::Url::parse(start.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let state = url
            .query_pairs()
            .find(|(key, _)| key == "state")
            .unwrap()
            .1
            .into_owned();
        let cookie = start.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let mut browser = HeaderMap::new();
        browser.insert(header::COOKIE, cookie.parse().unwrap());
        let flow = service
            .alinko
            .as_ref()
            .unwrap()
            .take(&browser, &state)
            .unwrap();
        assert_eq!(flow.pair, ticket.pair);
        assert!(matches!(
            flow.step,
            Step::Login {
                port: Some(54321),
                ..
            }
        ));
        let pair = ticket.pair;
        let returned = grant(&service, pair);
        let code = returned.code.clone();
        assert!(service.store.account(&hash).is_err());
        let wrong_pair = DesktopGrant {
            pair: Uuid::new_v4(),
            code: code.clone(),
        };
        assert!(
            complete_desktop(State(service.clone()), headers.clone(), Json(wrong_pair))
                .await
                .is_err()
        );
        let result = complete_desktop(State(service.clone()), headers.clone(), Json(returned))
            .await
            .unwrap()
            .into_response();
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(service.store.account(&hash).unwrap().name, "example");
        assert!(
            complete_desktop(State(service), headers, Json(DesktopGrant { pair, code }))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn desktop_rejects_wrong_device_cancelled_or_expired_grants() {
        let service = service();
        let (headers, hash) = device(4);
        let pair = service.store.create_pair(&hash).unwrap().code;
        let (other, _) = device(5);
        assert!(matches!(
            complete_desktop(State(service.clone()), other, Json(grant(&service, pair))).await,
            Err(Error::Unauthorized)
        ));
        let expired = grant(&service, pair);
        service
            .alinko
            .as_ref()
            .unwrap()
            .pending
            .lock()
            .unwrap()
            .get_mut(&expired.code)
            .unwrap()
            .expires = Instant::now();
        assert!(matches!(
            complete_desktop(State(service.clone()), headers.clone(), Json(expired)).await,
            Err(Error::Expired)
        ));
        let cancelled = grant(&service, pair);
        service.store.revoke(&hash).unwrap();
        assert!(matches!(
            complete_desktop(State(service.clone()), headers, Json(cancelled)).await,
            Err(Error::Expired)
        ));
        assert!(service.store.account(&hash).is_err());
    }

    #[test]
    fn callback_state_is_bound_to_one_browser_once_and_expires() {
        let provider = Alinko {
            client: oidc::Client::load(br#"{"client_id":"id","client_secret":"test"}"#).unwrap(),
            pending: Mutex::default(),
        };
        let login = |remaining| {
            provider
                .save(Flow {
                    pair: Uuid::new_v4(),
                    browser: Some("this-browser".into()),
                    expires: Instant::now() + Duration::from_secs(remaining),
                    step: Step::Login {
                        verifier: "pkce".into(),
                        nonce: "nonce".into(),
                        port: None,
                    },
                })
                .unwrap()
        };
        let state = login(PAIR_SECONDS);
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("__Host-OmniTrigger=other"),
        );
        assert!(provider.take(&headers, &state).is_err());
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("__Host-OmniTrigger=this-browser"),
        );
        assert!(provider.take(&headers, &state).is_ok());
        assert!(provider.take(&headers, &state).is_err());
        let expired = login(PAIR_SECONDS);
        provider
            .pending
            .lock()
            .unwrap()
            .get_mut(&expired)
            .unwrap()
            .expires = Instant::now();
        assert!(provider.take(&headers, &expired).is_err());
    }
}
