use std::convert::Infallible;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Request};
use axum::http::HeaderMap;
use axum::http::header::{AUTHORIZATION, COOKIE, SEC_WEBSOCKET_PROTOCOL, USER_AGENT};
use axum::http::request::Parts;
use evalora_database::AuditRecord;
use evalora_security::{API_KEY_PREFIX, hash_token};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::error::ApiError;
use crate::rate_limit::Bucket;
use crate::state::AppState;

/// Who is calling: a signed-in person, or an API key acting for its creator.
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: Uuid,
    /// The signed-in device. `None` for API keys.
    pub family: Option<Uuid>,
    /// API keys reach only the organization that issued them.
    pub only_organization: Option<Uuid>,
    pub ip: String,
}

impl Actor {
    pub fn may_enter(&self, organization: Uuid) -> bool {
        self.only_organization.is_none_or(|only| only == organization)
    }
}

impl AppState {
    async fn authenticate(&self, token: &str, ip: String) -> Result<Actor, ApiError> {
        if token.starts_with(API_KEY_PREFIX) {
            let owner = self.db().api_key_owner(&hash_token(token)).await?.ok_or(ApiError::Unauthorized)?;
            return Ok(Actor {
                user_id: owner.user_id,
                family: None,
                only_organization: Some(owner.organization_id),
                ip,
            });
        }
        let claims = self.services().jwt.verify_access(token).ok_or(ApiError::Unauthorized)?;
        if !self.db().is_family_active(claims.sub, claims.sid).await? {
            return Err(ApiError::Unauthorized);
        }
        Ok(Actor { user_id: claims.sub, family: Some(claims.sid), only_organization: None, ip })
    }

    /// Records a sensitive action. A failure is logged, but does not undo the action.
    pub(crate) async fn audit(
        &self,
        actor: &Actor,
        organization: Option<Uuid>,
        action: &str,
        resource: (&str, Option<Uuid>),
    ) {
        let record = AuditRecord {
            organization_id: organization,
            user_id: Some(actor.user_id),
            action,
            resource_type: resource.0,
            resource_id: resource.1,
            ip_address: &actor.ip,
        };
        if let Err(error) = self.db().audit(record).await {
            tracing::error!(%error, action, "could not write the audit log");
        }
    }

    pub(crate) fn limit(&self, bucket: Bucket, key: &str) -> Result<(), ApiError> {
        self.0.limiter.check(bucket, key).map_err(ApiError::RateLimited)
    }
}

pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(token.trim())
}

/// Web views cannot set headers on a WebSocket, so the token travels as a second
/// subprotocol. Unlike a query string, that does not end up in access logs.
fn socket_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(SEC_WEBSOCKET_PROTOCOL)?.to_str().ok()?;
    let mut protocols = value.split(',').map(str::trim);
    (protocols.next()? == SOCKET_PROTOCOL).then(|| protocols.next())?
}

pub const SOCKET_PROTOCOL: &str = "evalora";

pub fn token(headers: &HeaderMap) -> Option<&str> {
    bearer(headers).or_else(|| socket_token(headers))
}

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
}

pub fn user_agent(headers: &HeaderMap) -> &str {
    headers.get(USER_AGENT).and_then(|value| value.to_str().ok()).unwrap_or_default()
}

impl FromRequestParts<AppState> for Actor {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let ClientIp(ip) = client_ip(parts, state);
        let token = token(&parts.headers).ok_or(ApiError::Unauthorized)?;
        state.authenticate(token, ip).await
    }
}

/// A signed-in person. API keys are refused, so a leaked key cannot take over
/// the account or mint more keys.
pub struct Person(pub Actor);

impl FromRequestParts<AppState> for Person {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let actor = Actor::from_request_parts(parts, state).await?;
        if actor.family.is_none() { Err(ApiError::Forbidden) } else { Ok(Self(actor)) }
    }
}

pub struct ClientIp(pub String);

fn client_ip(parts: &Parts, state: &AppState) -> ClientIp {
    if state.config().trust_proxy {
        // The last entry is the one our own proxy added. Earlier ones can be forged.
        let forwarded = parts.headers.get_all("x-forwarded-for").iter().next_back();
        let last = forwarded.and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map(str::trim);
        if let Some(ip) = last.filter(|ip| !ip.is_empty()) {
            return ClientIp(ip.to_owned());
        }
    }
    let address = parts.extensions.get::<ConnectInfo<SocketAddr>>();
    ClientIp(address.map_or_else(|| "unknown".into(), |info| info.0.ip().to_string()))
}

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        Ok(client_ip(parts, state))
    }
}

/// A JSON body whose errors use Evalora's error shape.
pub struct Body<T>(pub T);

impl<T: DeserializeOwned> FromRequest<AppState> for Body<T> {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(JsonRejection::JsonDataError(error)) => Err(ApiError::BadRequest(error.body_text())),
            Err(error) => Err(ApiError::BadRequest(error.body_text())),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct Paging {
    /// Items per page, up to 100. The default is 20.
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

impl Paging {
    pub fn limit(&self) -> i64 {
        self.limit.unwrap_or(20).clamp(1, 100)
    }

    pub fn offset(&self) -> i64 {
        self.offset.unwrap_or(0).max(0)
    }
}
