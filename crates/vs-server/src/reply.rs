use aide::generate::GenContext;
use aide::openapi::{Operation, Response as Described};
use aide::operation::{OperationInput, OperationOutput};
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::{Json, RequestPartsExt};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::time::timeout;
use vs_api::{Done, ErrorCode, Failed, Outcome};

/// The answer to a command or a change.
pub(crate) struct Answer(pub Outcome);

impl From<Failed> for Answer {
    fn from(failed: Failed) -> Self {
        Self(Outcome::Failed(failed))
    }
}

pub(crate) fn status(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::BadRequest | ErrorCode::WrongKind => StatusCode::BAD_REQUEST,
        ErrorCode::ForeignPage => StatusCode::FORBIDDEN,
        ErrorCode::UnknownSource | ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::TransitionActive | ErrorCode::InUse | ErrorCode::Exists | ErrorCode::Full => {
            StatusCode::CONFLICT
        }
        ErrorCode::Unknown => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::NotSupported => StatusCode::NOT_IMPLEMENTED,
        ErrorCode::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

impl IntoResponse for Answer {
    fn into_response(self) -> Response {
        match self.0 {
            Outcome::Done(done) => Json(done).into_response(),
            Outcome::Failed(failed) => (status(failed.error.code), Json(failed)).into_response(),
        }
    }
}

impl OperationOutput for Answer {
    type Inner = Done;

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, Described)> {
        let done = Json::<Done>::operation_response(ctx, operation).map(|r| (Some(200), r));
        done.into_iter().chain(failures(ctx, operation)).collect()
    }
}

/// A piece of the state, or the reason why there is none.
pub(crate) struct Read<T>(pub Result<T, Failed>);

impl<T: Serialize> IntoResponse for Read<T> {
    fn into_response(self) -> Response {
        match self.0 {
            Ok(value) => Json(value).into_response(),
            Err(failed) => Answer::from(failed).into_response(),
        }
    }
}

impl<T: JsonSchema> OperationOutput for Read<T> {
    type Inner = T;

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, Described)> {
        let value = Json::<T>::operation_response(ctx, operation).map(|r| (Some(200), r));
        value.into_iter().chain(failures(ctx, operation)).collect()
    }
}

/// Every other status carries the same body.
fn failures(ctx: &mut GenContext, operation: &mut Operation) -> Option<(Option<u16>, Described)> {
    Json::<Failed>::operation_response(ctx, operation).map(|r| (None, r))
}

/// A JSON body. What cannot be read is answered in the same shape as every other failure. The rest of the request has
/// so many seconds to come: most bodies are small and the clients are near.
pub(crate) struct Body<T, const SECONDS: u64 = 3>(pub T);

impl<T: DeserializeOwned, S: Send + Sync, const SECONDS: u64> FromRequest<S> for Body<T, SECONDS> {
    type Rejection = Answer;

    async fn from_request(request: Request, state: &S) -> Result<Self, Answer> {
        let patience = Duration::from_secs(SECONDS);
        let read = timeout(patience, Json::from_request(request, state)).await;
        let text = match read {
            Ok(Ok(Json(body))) => return Ok(Self(body)),
            Ok(Err(e)) => JsonRejection::body_text(&e),
            Err(_) => "the rest of the request did not come".into(),
        };
        Err(Failed::new(ErrorCode::BadRequest, text).into())
    }
}

impl<T: JsonSchema, const SECONDS: u64> OperationInput for Body<T, SECONDS> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        Json::<T>::operation_input(ctx, operation);
    }
}

/// The part of the address in braces. An unknown word there means nothing is at the address.
pub(crate) struct Place<T>(pub T);

impl<T: DeserializeOwned + Send + 'static, S: Send + Sync> FromRequestParts<S> for Place<T> {
    type Rejection = Answer;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Answer> {
        parts
            .extract::<Path<T>>()
            .await
            .map(|Path(place)| Self(place))
            .map_err(|e| Failed::new(ErrorCode::NotFound, e.body_text()).into())
    }
}

impl<T: JsonSchema> OperationInput for Place<T> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        Path::<T>::operation_input(ctx, operation);
    }
}

/// Text from a client for the log. It cannot start a line of its own there.
pub(crate) struct OneLine<'a>(pub &'a str);

impl fmt::Display for OneLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|c| match c.is_control() {
            true => write!(f, "{}", c.escape_default()),
            false => write!(f, "{c}"),
        })
    }
}

/// Who asks, for the log: the name from the header `x-client`, and the address.
#[derive(Clone, Debug)]
pub(crate) struct Who {
    pub name: Option<String>,
    pub address: Option<SocketAddr>,
}

impl Who {
    pub fn named(mut self, name: &str) -> Self {
        self.name = Some(name.chars().take(64).collect());
        self
    }
}

impl fmt::Display for Who {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(name) = &self.name {
            write!(f, "{} ", OneLine(name))?;
        }
        match self.address {
            Some(address) => write!(f, "{address}"),
            None => f.write_str("?"),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Who {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let address = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0);
        let who = Self {
            name: None,
            address,
        };
        let name = parts.headers.get("x-client").and_then(|v| v.to_str().ok());
        Ok(match name {
            Some(name) => who.named(name),
            None => who,
        })
    }
}

impl OperationInput for Who {}
