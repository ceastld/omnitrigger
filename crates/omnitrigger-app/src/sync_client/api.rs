use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use omnitrigger_sync::{
    Account, Commit, PairRequest, PairTicket, Snapshot, ALINKO_ENDPOINT, MAX_BODY_BYTES,
};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::time::Duration;
use ureq::{http::Response, Body};
use url::{Host, Url};

#[derive(Clone)]
pub(super) struct Api {
    origin: Url,
    client: ureq::Agent,
}

pub(super) enum Save {
    Applied(Snapshot),
    Stale(Snapshot),
}

#[derive(Debug)]
pub(super) enum Error {
    InvalidEndpoint,
    InvalidResponse,
    Unauthorized,
    Unavailable,
    Busy,
    TooLarge,
}

impl Error {
    pub(super) fn message(&self) -> String {
        match self {
            Self::InvalidEndpoint => "请输入 HTTPS 服务地址。开发测试可使用本机回环地址。",
            Self::InvalidResponse => "无法校验同步服务的响应。",
            Self::Unauthorized => "账号会话已到期，请重新连接。",
            Self::Unavailable => "暂时无法连接同步服务，将保留本机修改。",
            Self::Busy => "同步服务暂时繁忙，请稍后重试。",
            Self::TooLarge => "同步内容超出服务端大小限制，请减少触发器数量或备注长度。",
        }
        .into()
    }
}

impl Api {
    pub(super) fn new(origin: &str) -> Result<Self, Error> {
        let origin = Url::parse(origin.trim()).map_err(|_| Error::InvalidEndpoint)?;
        let loopback = match origin.host() {
            Some(Host::Ipv4(value)) => value.is_loopback(),
            Some(Host::Ipv6(value)) => value.is_loopback(),
            Some(Host::Domain("localhost")) => true,
            _ => false,
        };
        if origin.host().is_none()
            || !(origin.scheme() == "https" || origin.scheme() == "http" && loopback)
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
            || (origin.path() != "/" && origin.as_str() != ALINKO_ENDPOINT)
        {
            return Err(Error::InvalidEndpoint);
        }
        Ok(Self {
            origin,
            client: ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(12)))
                .max_redirects(0)
                .http_status_as_error(false)
                .build()
                .into(),
        })
    }

    pub(super) fn origin(&self) -> &str {
        self.origin.as_str()
    }

    fn endpoint(&self, segment: &str) -> Url {
        self.origin.join(segment).expect("relative API endpoint")
    }

    pub(super) fn pair(&self) -> Result<(String, Url, Option<String>), Error> {
        let mut token = [0_u8; 32];
        getrandom::fill(&mut token).map_err(|_| Error::Unavailable)?;
        let hash = format!("{:x}", Sha256::digest(token));
        let pin = (self.origin() == ALINKO_ENDPOINT).then(|| omnitrigger_sync::pairing_pin(&hash));
        let response = self
            .client
            .post(self.endpoint("v1/pair").as_str())
            .send_json(PairRequest { token_hash: hash })
            .map_err(|_| Error::Unavailable)?;
        let ticket: PairTicket = read(response)?;
        if ticket.code.is_nil() {
            return Err(Error::InvalidResponse);
        }
        Ok((
            URL_SAFE_NO_PAD.encode(token),
            self.endpoint(&format!("pair/{}", ticket.code)),
            pin,
        ))
    }

    pub(super) fn account(&self, token: &str) -> Result<Account, Error> {
        self.get("v1/session", token)
    }

    pub(super) fn workspace(&self, token: &str) -> Result<Snapshot, Error> {
        let snapshot: Snapshot = self.get("v1/workspace", token)?;
        snapshot
            .data
            .validate()
            .map_err(|_| Error::InvalidResponse)?;
        Ok(snapshot)
    }

    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T, Error> {
        let response = self
            .client
            .get(self.endpoint(path).as_str())
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .map_err(|_| Error::Unavailable)?;
        read(response)
    }

    pub(super) fn commit(&self, token: &str, commit: Commit) -> Result<Save, Error> {
        let response = self
            .client
            .put(self.endpoint("v1/workspace").as_str())
            .header("Authorization", format!("Bearer {token}"))
            .send_json(commit)
            .map_err(|_| Error::Unavailable)?;
        if response.status().as_u16() == 413 {
            return Err(Error::TooLarge);
        }
        let stale = response.status().as_u16() == 409;
        let snapshot: Snapshot = if stale {
            decode(response)?
        } else {
            read(response)?
        };
        snapshot
            .data
            .validate()
            .map_err(|_| Error::InvalidResponse)?;
        Ok(if stale {
            Save::Stale(snapshot)
        } else {
            Save::Applied(snapshot)
        })
    }

    pub(super) fn revoke(&self, token: &str) -> Result<(), Error> {
        let response = self
            .client
            .delete(self.endpoint("v1/session").as_str())
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .map_err(|_| Error::Unavailable)?;
        if matches!(response.status().as_u16(), 204 | 401) {
            Ok(())
        } else {
            Err(Error::Unavailable)
        }
    }
}

fn read<T: DeserializeOwned>(response: Response<Body>) -> Result<T, Error> {
    match response.status().as_u16() {
        200 => decode(response),
        401 => Err(Error::Unauthorized),
        429 => Err(Error::Busy),
        500..=599 => Err(Error::Unavailable),
        _ => Err(Error::InvalidResponse),
    }
}

fn decode<T: DeserializeOwned>(mut response: Response<Body>) -> Result<T, Error> {
    response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES as u64)
        .read_json()
        .map_err(|_| Error::InvalidResponse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alinko_keeps_its_prefix_and_custom_origins_stay_restricted() {
        let api = Api::new(ALINKO_ENDPOINT).unwrap();
        for path in ["v1/pair", "pair/123", "v1/session", "v1/workspace"] {
            assert_eq!(
                api.endpoint(path).as_str(),
                format!("{ALINKO_ENDPOINT}{path}")
            );
        }
        assert!(Api::new("https://sync.example.com").is_ok());
        assert!(Api::new("http://127.0.0.1:8787").is_ok());
        for url in [
            "https://other.example/omnitrigger/",
            "http://account.alinko.cc/omnitrigger/",
            "https://account.alinko.cc/omnitrigger/?redirect=other",
            "https://account.alinko.cc@other.example/omnitrigger/",
        ] {
            assert!(matches!(Api::new(url), Err(Error::InvalidEndpoint)));
        }
    }
}
