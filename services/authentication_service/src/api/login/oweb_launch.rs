use axum::{
    Json,
    extract::{self, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use fusionauth::error::FusionAuthClientError;
use macro_middleware::tracking::ClientIp;
use tower_cookies::Cookies;

use crate::{
    api::{
        context::ApiContext,
        utils::{create_access_token_cookie, create_refresh_token_cookie},
    },
    generate_password::generate_random_password,
    outbound::oweb_satellite::{OwebSatelliteClient, email_from_access_token_jwt},
    service::user::email_code_signup::email_code_signup_data,
};
use shared_types::{
    authentication::login::request::OwebLaunchRequest,
    response::{EmptyResponse, ErrorResponse},
};

#[utoipa::path(
    post,
    operation_id = "oweb_launch_login",
    path = "/login/oweb/launch",
    responses(
        (status = 200, body = EmptyResponse),
        (status = 400, body = ErrorResponse),
        (status = 401, body = ErrorResponse),
        (status = 403, body = ErrorResponse),
        (status = 404, body = ErrorResponse),
        (status = 502, body = ErrorResponse),
    )
)]
#[tracing::instrument(skip(ctx, cookies, req), fields(client_ip = %ip_context))]
pub async fn handler(
    State(ctx): State<ApiContext>,
    ip_context: ClientIp,
    cookies: Cookies,
    extract::Json(req): extract::Json<OwebLaunchRequest>,
) -> Result<Response, Response> {
    let Some(oweb) = OwebSatelliteClient::from_env().map_err(|e| {
        tracing::error!(error=?e, "oweb satellite client");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                message: "unable to start satellite login".into(),
            }),
        )
            .into_response()
    })?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                message: "not found".into(),
            }),
        )
            .into_response());
    };

    let launch_token = req.launch_token.trim();
    if launch_token.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                message: "launch_token required".into(),
            }),
        )
            .into_response());
    }

    let redeemed = oweb.redeem_launch_token(launch_token).await.map_err(|e| {
        tracing::warn!(error=?e, "oweb launch redeem failed");
        e.into_response()
    })?;

    oweb.activate_app(&redeemed.access_token, "sso_launch")
        .await
        .map_err(|e| {
            tracing::warn!(error=?e, "oweb activate failed");
            e.into_response()
        })?;

    let email = email_from_access_token_jwt(&redeemed.access_token).ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            Json(ErrorResponse {
                message: "invalid upstream session".into(),
            }),
        )
            .into_response()
    })?;

    ensure_fusionauth_user(&ctx, &email, ip_context.origin_ip()).await?;

    let redirect_uri = format!(
        "{}/app/home",
        crate::config::BASE_URL.trim_end_matches('/')
    );
    let code = ctx
        .auth_client
        .start_passwordless_login(&email, &redirect_uri, None)
        .await
        .map_err(|e| {
            tracing::error!(error=?e, "satellite passwordless start");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    message: "unable to complete login".into(),
                }),
            )
                .into_response()
        })?;

    let session = ctx
        .auth_client
        .complete_passwordless_login(&code)
        .await
        .map_err(|e| {
            tracing::error!(error=?e, "satellite passwordless complete");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    message: "unable to complete login".into(),
                }),
            )
                .into_response()
        })?;

    cookies.add(create_access_token_cookie(&session.token));
    cookies.add(create_refresh_token_cookie(&session.refresh_token));

    Ok((StatusCode::OK, Json(EmptyResponse::default())).into_response())
}

async fn ensure_fusionauth_user(
    ctx: &ApiContext,
    email: &str,
    client_ip: std::net::IpAddr,
) -> Result<(), Response> {
    match ctx.auth_client.get_user_id_by_email(email).await {
        Ok(_) => Ok(()),
        Err(FusionAuthClientError::UserDoesNotExist) => {
            ctx.auth_client
                .create_user(
                    fusionauth::user::create::User {
                        email: email.into(),
                        password: generate_random_password().into(),
                        username: None,
                        data: Some(email_code_signup_data(false)),
                    },
                    true,
                    client_ip,
                )
                .await
                .map_err(|e| {
                    tracing::error!(error=?e, "satellite create user");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(ErrorResponse {
                            message: "unable to create account".into(),
                        }),
                    )
                        .into_response()
                })?;
            Ok(())
        }
        Err(e) => {
            tracing::error!(error=?e, "satellite user lookup");
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    message: "unable to complete login".into(),
                }),
            )
                .into_response())
        }
    }
}