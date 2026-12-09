use axum::{
    http::{header::SET_COOKIE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const API_PREFIX: &str = "/api/v2";
/// Name of the cookie blog-backend issues on sign-in and reads on every guarded route.
const BACKEND_TOKEN_COOKIE: &str = "auth-token";

#[derive(Debug)]
pub enum UpstreamError {
    BadCredentials,
    Unauthorized,
    Forbidden,
    Status(StatusCode),
    Transport(reqwest::Error),
}

impl From<reqwest::Error> for UpstreamError {
    fn from(error: reqwest::Error) -> Self {
        Self::Transport(error)
    }
}

impl IntoResponse for UpstreamError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::BadCredentials => (
                StatusCode::UNAUTHORIZED,
                "아이디 또는 비밀번호가 올바르지 않습니다.".to_string(),
            ),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "로그인이 필요합니다.".to_string()),
            Self::Forbidden => (StatusCode::FORBIDDEN, "관리자 계정이 아닙니다.".to_string()),
            Self::Status(status) => {
                tracing::error!("blog API answered {status}");
                (
                    StatusCode::BAD_GATEWAY,
                    format!("블로그 API 오류 ({status})"),
                )
            }
            Self::Transport(error) => {
                tracing::error!("blog API unreachable: {error}");
                (
                    StatusCode::BAD_GATEWAY,
                    "블로그 API에 연결하지 못했습니다.".to_string(),
                )
            }
        };

        (status, Json(json!({ "message": message }))).into_response()
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Account {
    pub name: String,
    pub role: String,
}

pub struct Reply<'a> {
    pub post_slug: &'a str,
    pub parent_comment_id: &'a str,
    pub name: &'a str,
    pub body: &'a str,
}

#[derive(Clone)]
pub struct BlogApi {
    client: Client,
    base_url: String,
}

impl BlogApi {
    pub fn new(base_url: String) -> Self {
        Self {
            client: Client::new(),
            base_url,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{API_PREFIX}{path}", self.base_url)
    }

    fn authed(&self, request: RequestBuilder, token: &str) -> RequestBuilder {
        request.header(
            reqwest::header::COOKIE,
            format!("{BACKEND_TOKEN_COOKIE}={token}"),
        )
    }

    /// Signs in and returns the backend session token, or `BadCredentials` when the backend refuses them.
    pub async fn sign_in(&self, name: &str, password: &str) -> Result<String, UpstreamError> {
        let response = self
            .client
            .post(self.url("/auth/signin"))
            .json(&json!({ "name": name, "password": password }))
            .send()
            .await?;

        ensure_success(response.status()).map_err(|error| match error {
            UpstreamError::Unauthorized => UpstreamError::BadCredentials,
            error => error,
        })?;
        extract_token(response.headers()).ok_or_else(|| {
            tracing::error!("sign-in succeeded without an {BACKEND_TOKEN_COOKIE} cookie");
            UpstreamError::Status(StatusCode::BAD_GATEWAY)
        })
    }

    pub async fn account(&self, token: &str) -> Result<Account, UpstreamError> {
        let response = self
            .authed(self.client.get(self.url("/auth/status")), token)
            .send()
            .await?;

        ensure_success(response.status())?;
        Ok(response.json().await?)
    }

    /// Newest comments first, replies included as flat entries carrying `parentCommentId`.
    pub async fn recent_comments(&self, limit: u32) -> Result<Value, UpstreamError> {
        let response = self
            .client
            .get(self.url("/recent"))
            .query(&[("limit", limit)])
            .send()
            .await?;

        ensure_success(response.status())?;
        Ok(response.json().await?)
    }

    pub async fn reply(&self, token: &str, reply: Reply<'_>) -> Result<(), UpstreamError> {
        let payload = json!({
            "postSlug": reply.post_slug,
            "parentCommentId": reply.parent_comment_id,
            "name": reply.name,
            "body": reply.body,
        });
        let response = self
            .authed(self.client.post(self.url("/comment/create")), token)
            .json(&payload)
            .send()
            .await?;

        ensure_success(response.status())
    }

    pub async fn delete_comment(&self, token: &str, id: &str) -> Result<(), UpstreamError> {
        let response = self
            .authed(
                self.client.delete(self.url(&format!("/comment/{id}"))),
                token,
            )
            .send()
            .await?;

        ensure_success(response.status())
    }
}

fn ensure_success(status: StatusCode) -> Result<(), UpstreamError> {
    match status {
        status if status.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(UpstreamError::Unauthorized),
        StatusCode::FORBIDDEN => Err(UpstreamError::Forbidden),
        status => Err(UpstreamError::Status(status)),
    }
}

/// Pulls the backend session token out of the sign-in response's `Set-Cookie` headers.
fn extract_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|cookie| cookie.split(';').next())
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == BACKEND_TOKEN_COOKIE)
        .map(|(_, value)| value.to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_token_reads_only_the_backend_session_cookie() {
        let cases: &[(&[&str], Option<&str>)] = &[
            (
                &["auth-token=a.b.c; Path=/; Secure; HttpOnly; SameSite=None; Domain=marshallku.com"],
                Some("a.b.c"),
            ),
            (&["blog-visitor-id=v1; Path=/", "auth-token=x.y.z; Path=/"], Some("x.y.z")),
            (&["auth-token-old=stale; Path=/"], None),
            (&["auth-token=; Max-Age=0"], None),
            (&[], None),
        ];

        for (set_cookies, expected) in cases {
            let mut headers = HeaderMap::new();
            for cookie in *set_cookies {
                headers.append(SET_COOKIE, cookie.parse().unwrap());
            }

            assert_eq!(
                extract_token(&headers).as_deref(),
                *expected,
                "{set_cookies:?}"
            );
        }
    }
}
