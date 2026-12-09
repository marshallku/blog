use axum::{
    async_trait,
    extract::{FromRequestParts, Path, Query, State},
    http::{
        header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, SET_COOKIE},
        request::Parts,
        StatusCode,
    },
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use cookie::{Cookie, SameSite};
use serde::Deserialize;
use serde_json::json;
use time::Duration;

use crate::{
    config::Config,
    upstream::{Account, BlogApi, Reply, UpstreamError},
};

const SESSION_COOKIE: &str = "blog-admin-session";
/// blog-backend tokens expire after a day, so the cookie never outlives the token it carries.
const SESSION_MAX_AGE: Duration = Duration::days(1);
const ROOT_ROLE: &str = "Root";
const DEFAULT_LIST_LIMIT: u32 = 100;
const MAX_LIST_LIMIT: u32 = 500;
const CSP: &str = "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

const INDEX_HTML: &str = include_str!("../assets/index.html");
const APP_JS: &str = include_str!("../assets/app.js");
const APP_CSS: &str = include_str!("../assets/app.css");

#[derive(Clone)]
pub struct AppState {
    pub api: BlogApi,
    pub config: Config,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/app.js", get(app_js))
        .route("/app.css", get(app_css))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/session", get(session).post(sign_in).delete(sign_out))
        .route("/api/comments", get(list_comments))
        .route("/api/comments/:id", delete(delete_comment))
        .route("/api/comments/:id/reply", post(reply))
        .with_state(state)
}

fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, "no-cache"),
            (CONTENT_SECURITY_POLICY, CSP),
        ],
        body,
    )
        .into_response()
}

async fn index() -> Response {
    asset("text/html; charset=utf-8", INDEX_HTML)
}

async fn app_js() -> Response {
    asset("text/javascript; charset=utf-8", APP_JS)
}

async fn app_css() -> Response {
    asset("text/css; charset=utf-8", APP_CSS)
}

fn bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "message": message }))).into_response()
}

/// A signed-in Root account; the backend token is re-validated on every request.
pub struct Session {
    token: String,
    account: Account,
}

#[async_trait]
impl FromRequestParts<AppState> for Session {
    type Rejection = UpstreamError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(Cookie::split_parse)
            .filter_map(Result::ok)
            .find(|cookie| cookie.name() == SESSION_COOKIE)
            .map(|cookie| cookie.value().to_string())
            .ok_or(UpstreamError::Unauthorized)?;

        let account = state.api.account(&token).await?;
        if account.role != ROOT_ROLE {
            return Err(UpstreamError::Forbidden);
        }

        Ok(Self { token, account })
    }
}

fn session_cookie(value: String, max_age: Duration) -> String {
    Cookie::build((SESSION_COOKIE, value))
        .path("/")
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Strict)
        .max_age(max_age)
        .build()
        .to_string()
}

async fn session(
    State(state): State<AppState>,
    Session { account, .. }: Session,
) -> Result<Response, UpstreamError> {
    Ok(Json(json!({ "name": account.name, "siteUrl": state.config.site_url })).into_response())
}

#[derive(Deserialize)]
struct SignInPayload {
    name: String,
    password: String,
}

async fn sign_in(
    State(state): State<AppState>,
    Json(payload): Json<SignInPayload>,
) -> Result<Response, UpstreamError> {
    let token = state.api.sign_in(&payload.name, &payload.password).await?;
    let account = state.api.account(&token).await?;
    if account.role != ROOT_ROLE {
        return Err(UpstreamError::Forbidden);
    }

    Ok((
        [(SET_COOKIE, session_cookie(token, SESSION_MAX_AGE))],
        Json(json!({ "name": account.name, "siteUrl": state.config.site_url })),
    )
        .into_response())
}

async fn sign_out() -> Response {
    (
        StatusCode::NO_CONTENT,
        [(SET_COOKIE, session_cookie(String::new(), Duration::ZERO))],
    )
        .into_response()
}

#[derive(Deserialize)]
struct ListQuery {
    limit: Option<u32>,
}

async fn list_comments(
    State(state): State<AppState>,
    _session: Session,
    Query(query): Query<ListQuery>,
) -> Result<Response, UpstreamError> {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let comments = state.api.recent_comments(limit).await?;

    Ok(Json(comments).into_response())
}

/// Comment ids are Mongo ObjectIds; anything else must not be spliced into an upstream path.
fn is_object_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Deserialize)]
struct ReplyPayload {
    #[serde(rename = "postSlug")]
    post_slug: String,
    body: String,
}

async fn reply(
    State(state): State<AppState>,
    Session { token, .. }: Session,
    Path(id): Path<String>,
    Json(payload): Json<ReplyPayload>,
) -> Result<Response, UpstreamError> {
    if !is_object_id(&id) {
        return Ok(bad_request("잘못된 댓글 ID입니다."));
    }
    if payload.body.trim().is_empty() || payload.post_slug.is_empty() {
        return Ok(bad_request("답글 내용이 비어 있습니다."));
    }

    let reply = Reply {
        post_slug: &payload.post_slug,
        parent_comment_id: &id,
        name: &state.config.author_name,
        body: payload.body.trim(),
    };
    state.api.reply(&token, reply).await?;

    Ok(StatusCode::CREATED.into_response())
}

async fn delete_comment(
    State(state): State<AppState>,
    Session { token, .. }: Session,
    Path(id): Path<String>,
) -> Result<Response, UpstreamError> {
    if !is_object_id(&id) {
        return Ok(bad_request("잘못된 댓글 ID입니다."));
    }

    state.api.delete_comment(&token, &id).await?;

    Ok(StatusCode::NO_CONTENT.into_response())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderMap;
    use tokio::net::TcpListener;

    use super::*;

    const ROOT_TOKEN: &str = "root-token";
    const USER_TOKEN: &str = "user-token";

    async fn spawn(app: Router) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{address}")
    }

    /// Stands in for blog-backend: `root`/`user` sign in, and their tokens resolve to those roles.
    async fn spawn_backend() -> String {
        async fn status(headers: HeaderMap) -> Response {
            let cookie = headers
                .get(COOKIE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            let role = match cookie {
                c if c == format!("auth-token={ROOT_TOKEN}") => ROOT_ROLE,
                c if c == format!("auth-token={USER_TOKEN}") => "User",
                _ => return StatusCode::UNAUTHORIZED.into_response(),
            };
            Json(json!({ "name": "someone", "role": role })).into_response()
        }

        async fn sign_in(Json(payload): Json<serde_json::Value>) -> Response {
            let token = match payload["name"].as_str() {
                Some("root") => ROOT_TOKEN,
                Some("user") => USER_TOKEN,
                _ => return StatusCode::UNAUTHORIZED.into_response(),
            };
            let cookie = format!("auth-token={token}; Path=/; Secure; HttpOnly");
            ([(SET_COOKIE, cookie)], Json(json!({}))).into_response()
        }

        spawn(
            Router::new()
                .route("/api/v2/auth/status", get(status))
                .route("/api/v2/auth/signin", post(sign_in))
                .route("/api/v2/recent", get(|| async { Json(json!([])) })),
        )
        .await
    }

    async fn spawn_admin() -> String {
        let api_url = spawn_backend().await;
        let config = Config {
            port: 0,
            api_url: api_url.clone(),
            site_url: "https://example.com".to_string(),
            author_name: "author".to_string(),
        };
        spawn(router(AppState {
            api: BlogApi::new(api_url),
            config,
        }))
        .await
    }

    #[tokio::test]
    async fn only_a_root_session_reaches_the_comment_api() {
        let admin = spawn_admin().await;
        let client = reqwest::Client::new();
        let cases = [
            (None, StatusCode::UNAUTHORIZED),
            (
                Some(format!("{SESSION_COOKIE}=forged")),
                StatusCode::UNAUTHORIZED,
            ),
            (
                Some(format!("auth-token={ROOT_TOKEN}")),
                StatusCode::UNAUTHORIZED,
            ),
            (
                Some(format!("{SESSION_COOKIE}={USER_TOKEN}")),
                StatusCode::FORBIDDEN,
            ),
            (
                Some(format!("other=1; {SESSION_COOKIE}={ROOT_TOKEN}")),
                StatusCode::OK,
            ),
        ];

        for (cookie, expected) in cases {
            let mut request = client.get(format!("{admin}/api/comments"));
            if let Some(cookie) = &cookie {
                request = request.header(COOKIE, cookie);
            }
            let status = request.send().await.unwrap().status();

            assert_eq!(status, expected, "cookie: {cookie:?}");
        }
    }

    #[tokio::test]
    async fn sign_in_issues_a_script_proof_cookie_to_root_only() {
        let admin = spawn_admin().await;
        let client = reqwest::Client::new();
        let sign_in = |name: &'static str| {
            client
                .post(format!("{admin}/api/session"))
                .json(&json!({ "name": name, "password": "pw" }))
                .send()
        };

        assert_eq!(
            sign_in("nobody").await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let user = sign_in("user").await.unwrap();
        assert_eq!(user.status(), StatusCode::FORBIDDEN);
        assert!(user.headers().get(SET_COOKIE).is_none());

        let root = sign_in("root").await.unwrap();
        assert_eq!(root.status(), StatusCode::OK);
        let cookie = root.headers()[SET_COOKIE].to_str().unwrap().to_string();
        let attributes: Vec<&str> = cookie.split(';').map(str::trim).collect();
        assert_eq!(attributes[0], format!("{SESSION_COOKIE}={ROOT_TOKEN}"));
        for attribute in ["HttpOnly", "Secure", "SameSite=Strict"] {
            assert!(
                attributes.contains(&attribute),
                "{attribute} missing from {cookie}"
            );
        }
    }
}
