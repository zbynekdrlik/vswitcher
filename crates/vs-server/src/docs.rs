use aide::openapi::{Info, OpenApi};
use aide::scalar::Scalar;
use aide::transform::TransformOpenApi;
use axum::Router;
use axum::http::HeaderName;
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::response::Html;
use axum::routing::get;
use serde_json::json;
use vs_api::{ClientMessage, ServerMessage};

use crate::App;

pub(crate) const PAGE: &str = "/api/v1/docs";
const OPENAPI: &str = "/api/v1/openapi.json";
const MESSAGES: &str = "/api/v1/messages.json";

/// A foreign page could lay ours under something else that people click on.
pub(crate) const OWN_FRAMES: [(HeaderName, &str); 1] =
    [(CONTENT_SECURITY_POLICY, "frame-ancestors 'self'")];

pub(crate) const WEBSOCKET: &str = "The first message is the whole state, then every change comes \
    at once. Commands go over the same connection. The messages in both directions are described \
    as JSON Schema in `/api/v1/messages.json`.";

pub(crate) const LIVE: &str = "For the page of vswitcher itself. The messages are those of \
    `wstack-view` and change with it; a program takes the multiview over NDI.";

pub(crate) fn description(version: &str) -> OpenApi {
    OpenApi {
        info: Info {
            title: "vswitcher".into(),
            version: version.into(),
            summary: Some("Controls and reads vswitcher on the strih".into()),
            ..Info::default()
        },
        ..OpenApi::default()
    }
}

pub(crate) fn finish(api: TransformOpenApi<'_>) -> TransformOpenApi<'_> {
    api.description(
        "A client that asks over HTTP can say its name in the header `x-client`; it is kept in \
         the log.",
    )
}

/// The page and the two descriptions. They are made once, at the start.
pub(crate) fn routes(description: &OpenApi) -> Router<App> {
    let openapi = json!(description).to_string();
    let messages = json!({
        "client": schemars::schema_for!(ClientMessage),
        "server": schemars::schema_for!(ServerMessage),
    })
    .to_string();
    let page = page();
    let json =
        |text: String| get(move || async move { ([(CONTENT_TYPE, "application/json")], text) });
    Router::new()
        .route(OPENAPI, json(openapi))
        .route(MESSAGES, json(messages))
        .route(PAGE, get(move || async move { (OWN_FRAMES, Html(page)) }))
}

/// The look of the page: fonts of the computer it is read on.
const LOOK: &str = ":root { --scalar-font: system-ui, sans-serif; \
    --scalar-font-code: ui-monospace, monospace; }";

/// The page to read. The library makes it for the internet: with fonts from its authors' server,
/// their look and an old way to name the description. The strih may have no internet, so the last
/// setting is replaced by ours; of a name that is there twice, JavaScript takes the later one.
fn page() -> String {
    let theirs =
        format!("spec: {{\n                        url: '{OPENAPI}'\n                    }}");
    let ours = format!(
        "url: '{OPENAPI}', withDefaultFonts: false, hideClientButton: true, \
         theme: 'default', customCss: '{LOOK}'"
    );
    Scalar::new(OPENAPI)
        .with_title("vswitcher API")
        .html()
        .replacen(&theirs, &ours, 1)
        .replacen("<head>", "<head><link rel=\"icon\" href=\"data:,\">", 1)
}
