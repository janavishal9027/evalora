//! Registers routes and describes them at the same time, so the OpenAPI document
//! cannot list an endpoint that does not exist or miss one that does.

use axum::Router;
use axum::handler::Handler;
use axum::routing::{MethodFilter, MethodRouter, on};
use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value, json};

use crate::state::AppState;

type SchemaFn = fn(&mut SchemaGenerator) -> Value;

fn schema_of<T: JsonSchema>(generator: &mut SchemaGenerator) -> Value {
    generator.subschema_for::<T>().to_value()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Auth {
    None,
    /// An access token or an API key.
    Account,
    /// The token of one interview session.
    Session,
}

pub struct Endpoint {
    path: &'static str,
    method: &'static str,
    summary: &'static str,
    router: MethodRouter<AppState>,
    auth: Auth,
    query: Option<SchemaFn>,
    body: Option<SchemaFn>,
    raw_body: Option<&'static str>,
    response: Option<SchemaFn>,
}

macro_rules! methods {
    ($($name:ident $filter:ident;)+) => {$(
        pub fn $name<H, T>(path: &'static str, summary: &'static str, handler: H) -> Endpoint
        where
            H: Handler<T, AppState>,
            T: 'static,
        {
            Endpoint {
                path,
                method: stringify!($name),
                summary,
                router: on(MethodFilter::$filter, handler),
                auth: Auth::Account,
                query: None,
                body: None,
                raw_body: None,
                response: None,
            }
        }
    )+};
}
methods! { get GET; post POST; put PUT; delete DELETE; }

impl Endpoint {
    pub fn auth(mut self, auth: Auth) -> Self {
        self.auth = auth;
        self
    }

    pub fn query<T: JsonSchema>(mut self) -> Self {
        self.query = Some(schema_of::<T>);
        self
    }

    pub fn body<T: JsonSchema>(mut self) -> Self {
        self.body = Some(schema_of::<T>);
        self
    }

    /// A body that is a file, or a multipart form with one.
    pub fn upload(mut self, content_type: &'static str) -> Self {
        self.raw_body = Some(content_type);
        self
    }

    pub fn returns<T: JsonSchema>(mut self) -> Self {
        self.response = Some(schema_of::<T>);
        self
    }

    /// Adds a layer to this route only, such as a larger body limit.
    pub fn with(mut self, change: impl FnOnce(MethodRouter<AppState>) -> MethodRouter<AppState>) -> Self {
        self.router = change(self.router);
        self
    }

    fn describe(&self, tag: &str, generator: &mut SchemaGenerator) -> Value {
        let mut parameters: Vec<Value> = self
            .path
            .split('/')
            .filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'))
            .map(|name| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } }))
            .collect();
        if let Some(query) = self.query {
            // Query types are flat structs, so their properties become parameters.
            let reference = query(generator);
            let name = reference["$ref"].as_str().and_then(|r| r.rsplit('/').next()).unwrap_or_default();
            let schema = generator.definitions_mut().remove(name).unwrap_or_default();
            for (name, schema) in schema["properties"].as_object().into_iter().flatten() {
                parameters.push(json!({ "name": name, "in": "query", "schema": schema }));
            }
        }
        let mut operation = json!({
            "tags": [tag],
            "summary": self.summary,
            "parameters": parameters,
            "responses": {
                "200": { "description": "Success" },
                "default": {
                    "description": "Error",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/ErrorBody" } } },
                },
            },
        });
        if let Some(body) = self.body {
            operation["requestBody"] =
                json!({ "required": true, "content": { "application/json": { "schema": body(generator) } } });
        }
        if let Some(content_type) = self.raw_body {
            let schema = if content_type.starts_with("multipart/") {
                json!({ "type": "object", "properties": { "file": { "type": "string", "format": "binary" } } })
            } else {
                json!({ "type": "string", "format": "binary" })
            };
            operation["requestBody"] =
                json!({ "required": true, "content": { content_type: { "schema": schema } } });
        }
        if let Some(response) = self.response {
            operation["responses"]["200"]["content"] =
                json!({ "application/json": { "schema": response(generator) } });
        }
        operation["security"] = match self.auth {
            Auth::None => json!([]),
            Auth::Account => json!([{ "account": [] }]),
            Auth::Session => json!([{ "session": [] }]),
        };
        operation
    }
}

/// Builds the router and its OpenAPI 3.1 document.
pub fn build(groups: Vec<(&'static str, Vec<Endpoint>)>, server: &str) -> (Router<AppState>, Value) {
    let mut generator = SchemaSettings::draft2020_12()
        .with(|s| s.definitions_path = "/components/schemas".into())
        .into_generator();
    schema_of::<evalora_domain::api::ErrorBody>(&mut generator);
    let mut router = Router::new();
    let mut paths = Map::new();
    for (tag, endpoints) in groups {
        for endpoint in endpoints {
            let operation = endpoint.describe(tag, &mut generator);
            let item = paths.entry(endpoint.path).or_insert_with(|| json!({}));
            item[endpoint.method] = operation;
            router = router.route(endpoint.path, endpoint.router);
        }
    }
    let document = json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Evalora API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Create interviews, invite candidates and read results. Authenticate with an API key from Project settings: `Authorization: Bearer evk_...`.",
        },
        "servers": [{ "url": format!("{server}/api/v1") }],
        "paths": paths,
        "components": {
            "schemas": generator.take_definitions(true),
            "securitySchemes": {
                "account": { "type": "http", "scheme": "bearer", "description": "An API key or an access token." },
                "session": { "type": "http", "scheme": "bearer", "description": "The token returned when a session starts." },
            },
        },
    });
    (router, document)
}
