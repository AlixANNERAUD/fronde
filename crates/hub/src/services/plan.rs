//! Match two small, already-read snapshots. Python can select pairs, never construct a
//! request. A gateway lease counts writes, not their contents, so a preview cannot spend it.

use super::operations;
use crate::config::{PYTHON_SOURCE, is_valid_name};
use crate::source::Tool;
use crate::tools::{CallContext, ToolDef, ToolHandler, ToolOutput};
use async_trait::async_trait;
use fronde_db::{DatabaseConnection, services};
use fronde_requests::{Caller, ThreadId};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub const PLAN_TOOL: &str = "code_run_python_plan";
const DESCRIPTION: &str = "Preview matches between snapshots only when the owner explicitly asks for a preview \
in the chat message that started this turn. \
No remote calls, approval or writes. Supply only non-secret integers. Python reads data['targets'] \
and data['references'] (id and facts, plus status for a previous write). Return a list of \
[target_id, reference_id] pairs, each target at most once. Never treat a preview as permission.";
const THREAD: &str = "Retry only when the owner asks for a preview in a new chat message.";
const INPUT: &str = "Use up to 64 rows per snapshot with unique positive ids, positive versions \
and up to 16 integer facts per row. Use integers within ±(2^53 - 1) and up to 8 KiB of Python.";
const CATALOGUE: &str = "Choose registered OpenAPI operations with an {id} path segment: \
PATCH or PUT on a writable service for targets and GET for references. Use services_describe.";
const STATUS: &str = "Use a completed journal entry from this thread for this exact target and operation, or omit previous_write.";
const MATCHES: &str = "Return only [target_id, reference_id] pairs from the supplied snapshots, each target at most once.";
const MAX_INTEGER: i64 = (1 << 53) - 1;
const MAX_ROWS: usize = 64;
const MAX_FACTS: usize = 16;
const MAX_CODE: usize = 8 << 10;
const MAX_NAME: usize = 256;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Row {
    /// Positive record number.
    #[schemars(range(min = 1, max = MAX_INTEGER))]
    id: i64,
    /// Positive snapshot revision, kept by the host.
    #[schemars(range(min = 1, max = MAX_INTEGER))]
    version: i64,
    /// Comparable numbers such as amount in cents and day number.
    #[schemars(length(max = MAX_FACTS), inner(range(min = -MAX_INTEGER, max = MAX_INTEGER)))]
    facts: Vec<i64>,
    /// Targets only: a completed journal entry for this thread and record.
    #[schemars(range(min = 1, max = MAX_INTEGER))]
    previous_write: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Args {
    /// Up to 8 KiB of sandboxed Python. No prints or tracebacks are returned.
    #[schemars(length(min = 1, max = MAX_CODE))]
    code: String,
    /// Registered PATCH or PUT operation, e.g. services/books/api.example/PATCH/items/{id}.
    #[schemars(length(min = 1, max = MAX_NAME))]
    target_operation: String,
    /// Registered GET operation with one {id} segment.
    #[schemars(length(min = 1, max = MAX_NAME))]
    reference_operation: String,
    #[schemars(length(max = MAX_ROWS))]
    targets: Vec<Row>,
    #[schemars(length(max = MAX_ROWS))]
    references: Vec<Row>,
}

/// The node checks that this exact live turn started with a direct chat message.
pub type CheckOwnerTurn =
    Arc<dyn Fn(ThreadId, u64) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

struct Planner {
    check_owner_turn: CheckOwnerTurn,
    db: DatabaseConnection,
    node: String,
    python: Arc<dyn ToolHandler>,
}

/// The calculator is supplied directly by the Python source. There is no registry to dispatch
/// arbitrary tool names through and no gateway client or credential store here.
pub fn python_plan(
    db: DatabaseConnection,
    node: String,
    python: Arc<dyn ToolHandler>,
    check_owner_turn: CheckOwnerTurn,
) -> Tool {
    let def = ToolDef {
        name: PLAN_TOOL.into(),
        description: DESCRIPTION.into(),
        input_schema: json!(schemars::schema_for!(Args)),
        deferred: true,
        source: PYTHON_SOURCE.into(),
    };
    (
        def,
        Arc::new(Planner {
            check_owner_turn,
            db,
            node,
            python,
        }),
    )
}

#[async_trait]
impl ToolHandler for Planner {
    async fn call(&self, _: Value) -> ToolOutput {
        ToolOutput::error(THREAD)
    }

    async fn call_as(&self, context: &CallContext, args: Value) -> ToolOutput {
        let (Caller::Thread(thread), Some(turn)) = (&context.caller, context.turn) else {
            return ToolOutput::error(THREAD);
        };
        let preview = async {
            if !(self.check_owner_turn)(*thread, turn).await {
                return Err(THREAD);
            }
            let result = self.preview(thread.0, turn, args).await;
            // A replacement turn must receive neither matches nor a lookup or script error.
            if !(self.check_owner_turn)(*thread, turn).await || context.cancelled.is_cancelled() {
                return Err(THREAD);
            }
            result
        };
        tokio::select! {
            biased;
            () = context.cancelled.cancelled() => ToolOutput::error(THREAD),
            result = preview => result.unwrap_or_else(ToolOutput::error),
        }
    }
}

fn versions(rows: &[Row]) -> Result<BTreeMap<i64, i64>, &'static str> {
    let mut versions = BTreeMap::new();
    if rows.len() > MAX_ROWS {
        return Err(INPUT);
    }
    for row in rows {
        if !(1..=MAX_INTEGER).contains(&row.id)
            || !(1..=MAX_INTEGER).contains(&row.version)
            || row
                .previous_write
                .is_some_and(|id| !(1..=MAX_INTEGER).contains(&id))
            || row.facts.len() > MAX_FACTS
            || row
                .facts
                .iter()
                .any(|n| !(-MAX_INTEGER..=MAX_INTEGER).contains(n))
            || versions.insert(row.id, row.version).is_some()
        {
            return Err(INPUT);
        }
    }
    Ok(versions)
}

struct Operation<'a> {
    service: &'a str,
    host: &'a str,
    method: &'a str,
    path: &'a str,
}

async fn operation<'a>(
    db: &DatabaseConnection,
    name: &'a str,
    target: bool,
) -> Result<Operation<'a>, &'static str> {
    if name.len() > MAX_NAME {
        return Err(CATALOGUE);
    }
    let (service, host, key) = operations::split_name(name).ok_or(CATALOGUE)?;
    let (method, path) = key.split_at(key.find('/').ok_or(CATALOGUE)?);
    let mut ids = 0;
    for segment in path.strip_suffix('/').unwrap_or(path).split('/').skip(1) {
        if segment == "{id}" {
            ids += 1;
        } else if segment.is_empty()
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(CATALOGUE);
        }
    }
    if !is_valid_name(service)
        || ids != 1
        || !matches!((target, method), (true, "PUT" | "PATCH") | (false, "GET"))
    {
        return Err(CATALOGUE);
    }
    let entry = operations::describe(db, name)
        .await
        .map_err(|_| CATALOGUE)?
        .ok_or(CATALOGUE)?;
    if entry["details"]["format"] != "openapi" || entry["method"] != method {
        return Err(CATALOGUE);
    }
    if target {
        let settings = services::find(db, service)
            .await
            .map_err(|_| CATALOGUE)?
            .ok_or(CATALOGUE)?;
        if !matches!(settings.policy.as_str(), "lease" | "allow") {
            return Err(CATALOGUE);
        }
    }
    Ok(Operation {
        service,
        host,
        method,
        path,
    })
}

fn project(row: &Row) -> Value {
    json!({"id": row.id, "facts":row.facts})
}

impl Planner {
    async fn targets(
        &self,
        thread: i64,
        op: &Operation<'_>,
        rows: &[Row],
    ) -> Result<Vec<Value>, &'static str> {
        let writes = rows
            .iter()
            .filter_map(|row| {
                row.previous_write
                    .map(|id| (id, op.path.replace("{id}", &row.id.to_string())))
            })
            .collect::<Vec<_>>();
        let mut statuses = services::journal::completed_statuses(
            &self.db, thread, op.service, op.host, op.method, &writes,
        )
        .await
        .map_err(|_| STATUS)?;
        let mut projected = Vec::with_capacity(rows.len());
        for row in rows {
            let mut value = project(row);
            if let Some(id) = row.previous_write {
                value["status"] = json!(statuses.remove(&id).ok_or(STATUS)?);
            }
            projected.push(value);
        }
        Ok(projected)
    }

    async fn preview(
        &self,
        thread: i64,
        turn: u64,
        input: Value,
    ) -> Result<ToolOutput, &'static str> {
        if !input.is_object() || input.to_string().len() > 64 << 10 {
            return Err("Supply the plan as a JSON object up to 64 KiB.");
        }
        // Serde also accepts positional arrays for structs; the tool schema only accepts objects.
        if ["targets", "references"].iter().any(|key| {
            !input[*key]
                .as_array()
                .is_some_and(|rows| rows.iter().all(Value::is_object))
        }) {
            return Err("Supply targets and references as arrays of row objects.");
        }
        let args = serde_json::from_value::<Args>(input).map_err(
            |_| "Use the plan schema without extra fields, strings in facts or credentials.",
        )?;
        if args.code.trim().is_empty()
            || args.code.len() > MAX_CODE
            || args.references.iter().any(|r| r.previous_write.is_some())
        {
            return Err(INPUT);
        }
        let mut targets = versions(&args.targets)?;
        let references = versions(&args.references)?;
        let target = operation(&self.db, &args.target_operation, true).await?;
        operation(&self.db, &args.reference_operation, false).await?;
        let data = json!({
            "targets": self.targets(thread, &target, &args.targets).await?,
            "references": args.references.iter().map(project).collect::<Vec<_>>(),
        });
        let mut reply = self
            .python
            .call(json!({"code":args.code, "data":data}))
            .await;
        if reply.is_error {
            return Err(
                "Check the Python code and size. Test the calculation with synthetic data in code_run_python.",
            );
        }
        let pairs = serde_json::from_value::<Vec<[i64; 2]>>(reply.value["value"].take())
            .map_err(|_| MATCHES)?;
        if pairs.len() > targets.len() {
            return Err(MATCHES);
        }
        let mut matches = Vec::new();
        for [target, reference] in pairs {
            let target_version = targets.remove(&target).ok_or(MATCHES)?;
            let reference_version = references.get(&reference).ok_or(MATCHES)?;
            matches.push(json!({ "target":target, "target_version":target_version,
                                 "reference":reference, "reference_version":reference_version }));
        }
        Ok(ToolOutput::ok(json!({
            "dry_run":true, "approved":false, "node_id":self.node, "thread_id":thread, "turn":turn,
            "target_operation":args.target_operation, "reference_operation":args.reference_operation,
            "matches":matches,
        })))
    }
}
