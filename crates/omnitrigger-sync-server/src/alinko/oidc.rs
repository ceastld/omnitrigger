//! 仅与固定的 Alinko 发行方通信。登录凭据通过服务管理器提供，不发给设备。
use super::Error;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{de::DeserializeOwned, Deserialize};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

const ISSUER: &str = "https://account.alinko.cc";
// 账号中心对同源回调采用站内登录。此固定中转只将授权响应转回原浏览器。
const CALLBACK: &str = "https://alinko.cc/omnitrigger/callback";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Client {
    client_id: String,
    client_secret: String,
}

#[derive(Clone)]
pub(super) struct Identity {
    pub subject: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Tokens {
    id_token: String,
    access_token: String,
    token_type: String,
}

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<PublicKey>,
}

#[derive(Deserialize)]
struct PublicKey {
    kid: String,
    kty: String,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

#[derive(Deserialize)]
struct Header {
    kid: String,
    alg: String,
    crit: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: serde_json::Value,
    sub: String,
    nonce: String,
    exp: u64,
    iat: u64,
    nbf: Option<u64>,
    azp: Option<String>,
    #[serde(rename = "tokenType")]
    token_type: String,
    at_hash: Option<String>,
    c_hash: Option<String>,
    owner: String,
    name: Option<String>,
    preferred_username: Option<String>,
}

fn decode(text: &str) -> Result<Vec<u8>, Error> {
    B64.decode(text).map_err(|_| Error::Unauthorized)
}

fn half_hash(s: &str) -> String {
    B64.encode(&Sha256::digest(s.as_bytes())[..16])
}

fn read<T: DeserializeOwned>(
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T, Error> {
    let mut response = response.map_err(|_| Error::Unavailable)?;
    if response.status() != 200 {
        return Err(Error::Unauthorized);
    }
    response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_json()
        .map_err(|_| Error::Unauthorized)
}

impl Client {
    pub(super) fn load(json: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        let client: Self = serde_json::from_slice(json).map_err(|_| "Alinko 应用凭据格式错误")?;
        if client.client_id.trim().is_empty() || client.client_secret.trim().is_empty() {
            return Err("Alinko 应用凭据不完整".into());
        }
        Ok(client)
    }

    pub(super) fn authorization_url(&self, state: &str, nonce: &str, verifier: &str) -> Url {
        let mut url = Url::parse(ISSUER)
            .unwrap()
            .join("login/oauth/authorize")
            .unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", CALLBACK),
            ("response_type", "code"),
            ("scope", "openid profile"),
            ("state", state),
            ("nonce", nonce),
            ("code_challenge_method", "S256"),
            (
                "code_challenge",
                &B64.encode(Sha256::digest(verifier.as_bytes())),
            ),
        ]);
        url
    }

    pub(super) fn exchange(
        &self,
        code: &str,
        verifier: &str,
        nonce: &str,
    ) -> Result<Identity, Error> {
        if !(1..=2048).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::Invalid);
        }
        let http: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(9)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let tokens: Tokens = read(
            http.post(format!("{ISSUER}/api/login/oauth/access_token"))
                .send_form([
                    ("grant_type", "authorization_code"),
                    ("client_id", self.client_id.as_str()),
                    ("client_secret", self.client_secret.as_str()),
                    ("redirect_uri", CALLBACK),
                    ("code", code),
                    ("code_verifier", verifier),
                ]),
        )?;
        let keys: KeySet = read(http.get(format!("{ISSUER}/.well-known/jwks")).call())?;
        let claims = verify_signature(&tokens.id_token, keys)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Unavailable)?
            .as_secs();
        self.identity(claims, nonce, code, &tokens, now)
    }

    fn identity(
        &self,
        claims: Claims,
        nonce: &str,
        code: &str,
        tokens: &Tokens,
        now: u64,
    ) -> Result<Identity, Error> {
        let audience = match &claims.aud {
            serde_json::Value::Array(values) if values.len() == 1 => values[0].as_str(),
            value => value.as_str(),
        };
        if claims.iss != ISSUER
            || audience != Some(self.client_id.as_str())
            || claims.azp.as_ref().is_some_and(|s| s != &self.client_id)
            || claims.owner != "alinko"
            || claims.token_type != "id-token"
            || claims.nonce != nonce
            || claims.exp <= now
            || claims.exp <= claims.iat
            || claims.iat > now + 60
            || now.saturating_sub(claims.iat) > super::PAIR_SECONDS + 60
            || claims.nbf.is_some_and(|t| t > now + 60)
            || !(1..=255).contains(&claims.sub.len())
            || !claims.sub.bytes().all(|b| b.is_ascii_graphic())
            || !tokens.token_type.eq_ignore_ascii_case("bearer")
            || tokens.access_token.is_empty()
            || claims
                .at_hash
                .is_some_and(|hash| hash != half_hash(&tokens.access_token))
            || claims.c_hash.is_some_and(|hash| hash != half_hash(code))
        {
            return Err(Error::Unauthorized);
        }
        let name = [claims.name, claims.preferred_username]
            .into_iter()
            .flatten()
            .map(|s| {
                s.trim()
                    .chars()
                    .filter(|c| {
                        !c.is_control()
                            && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
                    .take(100)
                    .collect::<String>()
            })
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| "Alinko 用户".into());
        Ok(Identity {
            subject: claims.sub,
            name,
        })
    }
}

fn verify_signature(jwt: &str, keys: KeySet) -> Result<Claims, Error> {
    let (message, signature) = jwt.rsplit_once('.').ok_or(Error::Unauthorized)?;
    let (header, body) = message.split_once('.').ok_or(Error::Unauthorized)?;
    let header: Header =
        serde_json::from_slice(&decode(header)?).map_err(|_| Error::Unauthorized)?;
    if header.alg != "RS256" || header.kid.is_empty() || header.crit.is_some() {
        return Err(Error::Unauthorized);
    }
    let mut candidates = keys.keys.into_iter().filter(|key| key.kid == header.kid);
    let key = candidates.next().ok_or(Error::Unauthorized)?;
    if candidates.next().is_some()
        || key.kty != "RSA"
        || key.alg.is_some_and(|alg| alg != "RS256")
        || key.usage.is_some_and(|usage| usage != "sig")
    {
        return Err(Error::Unauthorized);
    }
    RsaPublicKeyComponents {
        n: decode(&key.n.ok_or(Error::Unauthorized)?)?,
        e: decode(&key.e.ok_or(Error::Unauthorized)?)?,
    }
    .verify(
        &RSA_PKCS1_2048_8192_SHA256,
        message.as_bytes(),
        &decode(signature)?,
    )
    .map_err(|_| Error::Unauthorized)?;
    serde_json::from_slice(&decode(body)?).map_err(|_| Error::Unauthorized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn client() -> Client {
        Client {
            client_id: "omni".into(),
            client_secret: "test-credential".into(),
        }
    }

    #[test]
    fn authorize_uses_only_public_material_and_s256() {
        let url = client().authorization_url("state", "nonce", "verifier");
        assert_eq!(url.origin().ascii_serialization(), ISSUER);
        assert_eq!(url.path(), "/login/oauth/authorize");
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["scope"], "openid profile");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(
            query["code_challenge"],
            B64.encode(Sha256::digest(b"verifier"))
        );
        assert_eq!(query["redirect_uri"], CALLBACK);
        assert!(!url.as_str().contains("test-credential"));
        assert!(!url.as_str().contains("verifier"));
    }

    #[test]
    fn login_requires_matching_issuer_client_subject_nonce_and_time() {
        let tokens = Tokens {
            id_token: String::new(),
            access_token: "access".into(),
            token_type: "Bearer".into(),
        };
        let valid = json!({
            "iss": ISSUER, "aud": ["omni"], "sub": "stable-id", "nonce": "nonce",
            "exp": 1100, "iat": 990, "owner": "alinko", "tokenType": "id-token",
            "name": "  测试  ", "c_hash": half_hash("code"), "at_hash": half_hash("access")
        });
        let check = |v| {
            client().identity(
                serde_json::from_value(v).unwrap(),
                "nonce",
                "code",
                &tokens,
                1000,
            )
        };
        assert_eq!(check(valid.clone()).unwrap().name, "测试");
        for (key, value) in [
            ("iss", json!("https://other.example")),
            ("aud", json!(["omni", "other"])),
            ("azp", json!("other")),
            ("owner", json!("other")),
            ("sub", json!("")),
            ("nonce", json!("other")),
            ("exp", json!(1000)),
            ("iat", json!(1061)),
            ("nbf", json!(1061)),
            ("tokenType", json!("access-token")),
            ("at_hash", json!("wrong")),
            ("c_hash", json!("wrong")),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(matches!(check(invalid), Err(Error::Unauthorized)), "{key}");
        }
    }
}
