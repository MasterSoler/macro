//! Server-to-server calls to OWeb for private satellite login (OneID launch redeem
//! and post-redeem activation). Launch tokens are never logged.

use serde::Deserialize;
const DEFAULT_OWEB_API_BASE: &str = "https://oweb.one";
const DEFAULT_SATELLITE_APP_ID: &str = "macro";

#[derive(Debug, Deserialize)]
pub(crate) struct RedeemLaunchResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    pub org_id: String,
    pub user_id: String,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum OwebSatelliteError {
    #[error("satellite SSO is disabled")]
    Disabled,
    #[error("upstream refused redeem")]
    RedeemRefused { status: reqwest::StatusCode, code: String },
    #[error("upstream refused activation")]
    ActivateRefused { status: reqwest::StatusCode, code: String },
    #[error(transparent)]
    Transport(#[from] reqwest::Error),
}

pub(crate) struct OwebSatelliteClient {
    http: reqwest::Client,
    api_base: String,
    app_id: String,
}

impl OwebSatelliteClient {
    pub(crate) fn from_env() -> Result<Option<Self>, reqwest::Error> {
        let enabled = std::env::var("OWEB_SATELLITE_ENABLED").ok().as_deref() == Some("true");
        if !enabled {
            return Ok(None);
        }
        let api_base = std::env::var("OWEB_API_BASE_URL")
            .unwrap_or_else(|_| DEFAULT_OWEB_API_BASE.to_string());
        let app_id = std::env::var("OWEB_SATELLITE_APP_ID")
            .unwrap_or_else(|_| DEFAULT_SATELLITE_APP_ID.to_string());
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Some(Self {
            http,
            api_base: api_base.trim_end_matches('/').to_string(),
            app_id,
        }))
    }

    pub(crate) async fn redeem_launch_token(
        &self,
        launch_token: &str,
    ) -> Result<RedeemLaunchResponse, OwebSatelliteError> {
        let url = format!("{}/api/v1/ecosystem/redeem-launch-token", self.api_base);
        let res = self
            .http
            .post(url)
            .json(&serde_json::json!({
                "launch_token": launch_token,
                "app_id": self.app_id,
            }))
            .send()
            .await?;
        let status = res.status();
        if status.is_success() {
            return res
                .json::<RedeemLaunchResponse>()
                .await
                .map_err(OwebSatelliteError::Transport);
        }
        let code = redeem_error_code(res).await;
        Err(OwebSatelliteError::RedeemRefused { status, code })
    }

    pub(crate) async fn activate_app(
        &self,
        access_token: &str,
        kind: &str,
    ) -> Result<(), OwebSatelliteError> {
        let url = format!("{}/api/v1/oneid/activate", self.api_base);
        let res = self
            .http
            .post(url)
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {access_token}"))
            .json(&serde_json::json!({
                "app_id": self.app_id,
                "activation_kind": kind,
            }))
            .send()
            .await?;
        let status = res.status();
        if status.is_success() {
            return Ok(());
        }
        let code = redeem_error_code(res).await;
        Err(OwebSatelliteError::ActivateRefused { status, code })
    }
}

async fn redeem_error_code(res: reqwest::Response) -> String {
    #[derive(Deserialize)]
    struct Body {
        error: Option<String>,
    }
    res.json::<Body>()
        .await
        .ok()
        .and_then(|b| b.error)
        .unwrap_or_else(|| "upstream_error".into())
}

impl OwebSatelliteError {
    pub(crate) fn into_response(self) -> axum::response::Response {
        use axum::{Json, http::StatusCode, response::IntoResponse};
        use shared_types::response::ErrorResponse;

        match self {
            Self::Disabled => (
                StatusCode::NOT_FOUND,
                Json(ErrorResponse {
                    message: "not found".into(),
                }),
            )
                .into_response(),
            Self::RedeemRefused { status, code } | Self::ActivateRefused { status, code } => {
                let mapped = match (status.as_u16(), code.as_str()) {
                    (400, _) => StatusCode::BAD_REQUEST,
                    (401, _) | (409, _) => StatusCode::UNAUTHORIZED,
                    (403, "app_access_denied") => StatusCode::FORBIDDEN,
                    (403, _) => StatusCode::FORBIDDEN,
                    (404, _) => StatusCode::NOT_FOUND,
                    _ => StatusCode::BAD_GATEWAY,
                };
                (
                    mapped,
                    Json(ErrorResponse {
                        message: code,
                    }),
                )
                    .into_response()
            }
            Self::Transport(e) => {
                tracing::warn!(error=?e, "oweb satellite upstream");
                (
                    StatusCode::BAD_GATEWAY,
                    Json(ErrorResponse {
                        message: "sign-in service is temporarily unavailable".into(),
                    }),
                )
                    .into_response()
            }
        }
    }
}

/// Email claim from a Supabase-style JWT payload (signature verification is
/// OWeb's job at redeem time; this only reads the issued token's payload).
pub(crate) fn email_from_access_token_jwt(access_token: &str) -> Option<String> {
    let payload = access_token.split('.').nth(1)?;
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        payload,
    )
    .ok()?;
    #[derive(Deserialize)]
    struct Claims {
        email: Option<String>,
    }
    let claims: Claims = serde_json::from_slice(&bytes).ok()?;
    claims.email.map(|e| e.trim().to_lowercase()).filter(|e| {
        email_validator::is_valid_email(e)
    })
}