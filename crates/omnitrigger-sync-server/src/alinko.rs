//! 账号中心签发身份，桌面仍只持有 OmniTrigger 单设备会话。
mod oidc;

use crate::{database, page, Error, Service};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Redirect, Response},
    Form,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use omnitrigger_sync::PAIR_SECONDS;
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
    browser: String,
    expires: Instant,
    step: Step,
}

enum Step {
    Login { verifier: String, nonce: String },
    Confirm(oidc::Identity),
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
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let flow = pending.get(state).ok_or(Error::Expired)?;
        if flow.browser != browser || Instant::now() >= flow.expires {
            return Err(Error::Expired);
        }
        pending.remove(state).ok_or(Error::Expired)
    }
}

pub(super) async fn start(
    State(service): State<Service>,
    Path(pair): Path<Uuid>,
) -> Result<Response, Error> {
    let alinko = service.alinko.clone().ok_or(Error::Unavailable)?;
    database(service, move |store| store.check_pair(pair)).await?;
    let (browser, verifier, nonce) = (random()?, random()?, random()?);
    let state = alinko.save(Flow {
        pair,
        browser: browser.clone(),
        expires: Instant::now() + Duration::from_secs(PAIR_SECONDS),
        step: Step::Login {
            verifier: verifier.clone(),
            nonce: nonce.clone(),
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
    let Step::Login { verifier, nonce } = flow.step else {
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
    confirmation(
        &alinko,
        Flow {
            step: Step::Confirm(identity),
            ..flow
        },
        "",
    )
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
        store.approve_alinko(pair, &identity.subject, &identity.name, &form.pin)
    })
    .await
    {
        Ok(()) => {
            let mut result = page("<h1>已连接 Alinko</h1><p>请返回 OmniTrigger，在设置中开启同步。现在可以关闭此页。</p>".into());
            result.headers_mut().insert(
                header::SET_COOKIE,
                HeaderValue::from_static(
                    "__Host-OmniTrigger=; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age=0",
                ),
            );
            Ok(result)
        }
        Err(Error::WrongPin) => confirmation(&alinko, flow, "配对码不正确，请重新输入。"),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    browser: "this-browser".into(),
                    expires: Instant::now() + Duration::from_secs(remaining),
                    step: Step::Login {
                        verifier: "pkce".into(),
                        nonce: "nonce".into(),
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
        assert!(provider.take(&headers, &login(0)).is_err());
    }
}
