use anyhow::{Context as _, ensure};
use fronde_db::{
    DatabaseConnection,
    services::{self, AllowedOrigin},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SCHEMA_LIMIT: usize = 1024 * 1024;

#[derive(Deserialize, Serialize)]
struct Operation {
    key: String,
    title: String,
    description: String,
    path: String,
    method: String,
    details: Value,
}

pub(super) fn catalogue(document: &Value, path: Option<&str>) -> anyhow::Result<String> {
    ensure!(
        serde_json::to_vec(document)?.len() <= SCHEMA_LIMIT,
        "Use a JSON schema up to 1 MiB."
    );
    let operations = if document["openapi"]
        .as_str()
        .is_some_and(|version| version.starts_with("3."))
    {
        openapi(document, checked_path(path.unwrap_or("/"))?)?
    } else {
        let schema = document
            .pointer("/data/__schema")
            .or_else(|| document.get("__schema"))
            .context("Use an OpenAPI 3 document or a GraphQL introspection result in JSON.")?;
        graphql(schema, checked_path(path.unwrap_or("/graphql"))?)?
    };
    ensure!(
        !operations.is_empty(),
        "Use a schema that defines operations."
    );
    Ok(serde_json::to_string(&operations)?)
}

fn checked_path(path: &str) -> anyhow::Result<&str> {
    ensure!(
        path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains(['?', '#', '\\'])
            && !path
                .chars()
                .any(|character| character.is_whitespace() || character.is_control()),
        "Use a path that starts with / and has no query or fragment."
    );
    Ok(path)
}

fn openapi(document: &Value, prefix: &str) -> anyhow::Result<Vec<Operation>> {
    let paths = document["paths"]
        .as_object()
        .context("Use an OpenAPI document with a paths object.")?;
    let mut operations = Vec::new();
    for (path, entry) in paths.iter().filter(|(path, _)| path.starts_with('/')) {
        let path = format!("{}{}", prefix.trim_end_matches('/'), checked_path(path)?);
        for method in [
            "get", "head", "post", "put", "patch", "delete", "options", "trace",
        ] {
            let Some(operation) = entry.get(method).filter(|value| value.is_object()) else {
                continue;
            };
            let method = method.to_ascii_uppercase();
            let key = format!("{method}{path}");
            operations.push(Operation {
                title: label(&operation["operationId"], &key),
                description: label(
                    &operation["summary"],
                    operation["description"].as_str().unwrap_or(&key),
                ),
                details: json!({
                    "format": "openapi",
                    "path_parameters": entry["parameters"],
                    "operation_parameters": operation["parameters"],
                    "request_body": operation["requestBody"],
                }),
                key,
                path: path.clone(),
                method,
            });
        }
    }
    Ok(operations)
}

fn graphql(schema: &Value, path: &str) -> anyhow::Result<Vec<Operation>> {
    let types = schema["types"]
        .as_array()
        .context("Use a GraphQL introspection result that includes types and fields.")?;
    let mut operations = Vec::new();
    for (kind, root, method) in [
        ("query", "queryType", "GET"),
        ("mutation", "mutationType", "POST"),
    ] {
        let Some(root) = schema[root]["name"].as_str() else {
            continue;
        };
        let fields = types
            .iter()
            .find(|entry| entry["name"].as_str() == Some(root))
            .and_then(|entry| entry["fields"].as_array())
            .context("Include the fields of the root types in the introspection result.")?;
        for field in fields {
            let Some(name) = field["name"]
                .as_str()
                .filter(|name| !name.starts_with("__"))
            else {
                continue;
            };
            let key = format!("{kind}/{name}");
            operations.push(Operation {
                title: name.to_owned(),
                description: label(&field["description"], &key),
                path: path.to_owned(),
                method: method.to_owned(),
                details: json!({
                    "format": "graphql",
                    "kind": kind,
                    "field": name,
                    "arguments": field["args"],
                    "return_type": field["type"],
                }),
                key,
            });
        }
    }
    Ok(operations)
}

fn label(value: &Value, fallback: &str) -> String {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(fallback)
        .chars()
        .take(500)
        .collect()
}

fn read(origin: &AllowedOrigin) -> anyhow::Result<Vec<Operation>> {
    origin
        .operations
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map(|operations| operations.unwrap_or_default())
        .context("Cannot read the service operation catalogue.")
}

fn name(origin: &AllowedOrigin, operation: &Operation) -> String {
    format!(
        "services/{}/{}/{}",
        origin.service, origin.authority, operation.key
    )
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

pub(crate) fn search(
    origins: &[AllowedOrigin],
    need: &str,
    limit: usize,
) -> anyhow::Result<Vec<Value>> {
    let mut matches = Vec::new();
    for origin in origins {
        for operation in read(origin)? {
            let keywords = format!(
                "{} {} {} {} {}",
                operation.key,
                operation.title,
                operation.description,
                origin.service,
                origin.authority
            )
            .to_lowercase();
            let score = words(need)
                .filter(|word| {
                    word.chars().count() >= 3
                        && words(&keywords).any(|keyword| keyword.starts_with(word))
                })
                .count();
            if score > 0 {
                matches.push((score, name(origin, &operation), operation.description));
            }
        }
    }
    matches.sort_by(|first, second| second.0.cmp(&first.0).then_with(|| first.1.cmp(&second.1)));
    Ok(matches
        .into_iter()
        .take(limit)
        .map(|(_, name, description)| json!({"operation": name, "description": description}))
        .collect())
}

pub(super) async fn describe(db: &DatabaseConnection, name: &str) -> anyhow::Result<Option<Value>> {
    let Some((service, authority, key)) = split_name(name) else {
        return Ok(None);
    };
    let Some(origin) = services::origin(db, service, authority).await? else {
        return Ok(None);
    };
    Ok(read(&origin)?
        .into_iter()
        .find(|operation| operation.key == key)
        .map(|operation| {
            json!({
                "name": name,
                "description": operation.description,
                "title": operation.title,
                "origin": origin.origin,
                "method": operation.method,
                "gateway_path": format!("/{service}/{authority}{}", operation.path),
                "details": operation.details,
            })
        }))
}

pub(super) fn split_name(name: &str) -> Option<(&str, &str, &str)> {
    let (service, operation) = name.strip_prefix("services/")?.split_once('/')?;
    let (authority, key) = operation.split_once('/')?;
    Some((service, authority, key))
}
