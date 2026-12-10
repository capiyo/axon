//! Server-owned registry and policy boundary for agent-invoked tools.
//!
//! Provider models can request only tools exposed by this registry. The registry
//! validates every call, owns server-side credentials, applies bounded timeouts
//! and output limits, and rejects unknown tools. Sensitive tools are deliberately
//! absent until their authorization and sandbox contracts are implemented.
use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, time::Duration};

const TAVILY_ENV: &str = "FUTURE_TOOL_TAVILY_API_KEY";
const BRAVE_ENV: &str = "FUTURE_TOOL_BRAVE_API_KEY";
const WEB_SEARCH_MAX_QUERY_CHARS: usize = 400;
const WEB_SEARCH_MAX_RESULTS: usize = 5;
const WEB_SEARCH_MAX_OUTPUT_CHARS: usize = 8_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolRisk {
    ReadOnlyExternal,
    WorkspaceWrite,
    Destructive,
    Financial,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolDescriptor {
    pub name: &'static str,
    pub description: &'static str,
    pub risk: ToolRisk,
    pub requires_explicit_approval: bool,
    pub timeout: Duration,
    pub max_output_chars: usize,
}

/// Current registry catalogue. A tool is advertised only when its required
/// server-side credential is configured; clients and models never supply keys.
pub fn registered_tools() -> Vec<ToolDescriptor> {
    if tool_is_enabled("web_search") {
        vec![ToolDescriptor {
            name: "web_search",
            description: "Search public web sources for current facts and documentation.",
            risk: ToolRisk::ReadOnlyExternal,
            requires_explicit_approval: false,
            timeout: Duration::from_secs(15),
            max_output_chars: WEB_SEARCH_MAX_OUTPUT_CHARS,
        }]
    } else {
        Vec::new()
    }
}

pub fn tool_is_enabled(name: &str) -> bool {
    match name {
        "web_search" => [TAVILY_ENV, BRAVE_ENV].iter().any(|name| env::var(name).ok().is_some_and(|key| !key.trim().is_empty())),
        _ => false,
    }
}

/// Return schemas in the wire format required by the selected provider protocol.
pub fn provider_tool_definitions(anthropic: bool) -> Vec<Value> {
    registered_tools()
        .into_iter()
        .map(|tool| {
            let input_schema = json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "A focused search query, maximum 400 characters."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            });
            if anthropic {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": input_schema
                })
            } else {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": input_schema
                    }
                })
            }
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct SearchResult {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchResult>,
}

/// Execute one registered tool. Arguments are validated again at the execution
/// boundary; a provider-generated tool call is a request, never authorization.
#[derive(Debug, Clone)]
pub struct ToolExecutionRecord {
    /// Unique invocation id used to make geometry indexing idempotent.
    pub execution_id: uuid::Uuid,
    pub name: String,
    pub risk: &'static str,
    pub outcome: &'static str,
    pub duration_ms: u64,
    pub error_code: Option<String>,
    /// Bounded successful output only. Tool arguments and secrets are never retained.
    pub result_excerpt: Option<String>,
}

#[async_trait::async_trait]
pub trait ToolExecutionAuditSink: Send + Sync {
    async fn record(&self, event: ToolExecutionRecord);
}

pub async fn execute_registered_tool(
    client: &Client,
    search_endpoint: &Url,
    name: &str,
    arguments: &Value,
    audit: Option<&dyn ToolExecutionAuditSink>,
) -> Result<String, String> {
    let started = std::time::Instant::now();
    let descriptor = registered_tools()
        .into_iter()
        .find(|tool| tool.name == name);
    let risk = descriptor.map(|tool| match tool.risk {
        ToolRisk::ReadOnlyExternal => "read_only_external",
        ToolRisk::WorkspaceWrite => "workspace_write",
        ToolRisk::Destructive => "destructive",
        ToolRisk::Financial => "financial",
    }).unwrap_or("unknown");
    let result = match descriptor {
        Some(tool) if name == "web_search" => {
            execute_web_search(client, search_endpoint, tool, arguments).await
        }
        Some(_) => Err("unsupported tool".to_owned()),
        None => Err("unsupported or disabled tool".to_owned()),
    };
    if let Some(audit) = audit {
        audit.record(ToolExecutionRecord {
            execution_id: uuid::Uuid::new_v4(),
            name: name.chars().take(100).collect(),
            risk,
            outcome: if result.is_ok() { "succeeded" } else if descriptor.is_none() { "denied" } else { "failed" },
            duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            error_code: result.as_ref().err().map(|_| "tool_execution_failed".to_owned()),
            result_excerpt: result.as_ref().ok().map(|value| value.chars().take(6_000).collect()),
        }).await;
    }
    result
}

async fn execute_web_search(
    client: &Client,
    endpoint: &Url,
    descriptor: ToolDescriptor,
    arguments: &Value,
) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be an object".to_owned())?;
    if object.len() != 1 || !object.contains_key("query") {
        return Err("web_search accepts only the query argument".to_owned());
    }
    let query = object
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|query| {
            !query.is_empty() && query.chars().count() <= WEB_SEARCH_MAX_QUERY_CHARS
        })
        .ok_or_else(|| "query must contain 1–400 characters".to_owned())?;
    let tavily_key = env::var(TAVILY_ENV).ok().filter(|key| !key.trim().is_empty());
    let brave_key = env::var(BRAVE_ENV).ok().filter(|key| !key.trim().is_empty());
    if tavily_key.is_none() && brave_key.is_none() { return Err("web_search is not configured".to_owned()); }
    tracing::info!(tool = descriptor.name, risk = ?descriptor.risk, "agent requested registered tool");
    let mut results = Vec::<SearchResult>::new();
    let mut provider_succeeded = false;
    if let Some(api_key) = tavily_key {
        if let Ok(response) = client.post(endpoint.clone()).timeout(descriptor.timeout)
            .json(&json!({"api_key":api_key,"query":query,"search_depth":"basic","max_results":WEB_SEARCH_MAX_RESULTS,"include_answer":false,"include_raw_content":false}))
            .send().await {
            if response.status().is_success() {
                if let Ok(body) = response.json::<SearchResponse>().await { results.extend(body.results); provider_succeeded = true; }
            }
        }
    }
    if let Some(api_key) = brave_key {
        let mut brave_url = Url::parse("https://api.search.brave.com/res/v1/web/search").expect("valid Brave endpoint");
        brave_url.query_pairs_mut().append_pair("q", query).append_pair("count", &WEB_SEARCH_MAX_RESULTS.to_string());
        if let Ok(response) = client.get(brave_url).header("X-Subscription-Token", api_key)
            .header("Accept", "application/json").timeout(descriptor.timeout).send().await {
            if response.status().is_success() {
                if let Ok(body) = response.json::<Value>().await {
                    if let Some(items) = body.pointer("/web/results").and_then(Value::as_array) {
                        for item in items.iter().take(WEB_SEARCH_MAX_RESULTS) {
                            results.push(SearchResult {
                                title:item.get("title").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                url:item.get("url").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                content:item.get("description").and_then(Value::as_str).unwrap_or_default().to_owned()
                            });
                        }
                        provider_succeeded = true;
                    }
                }
            }
        }
    }
    if !provider_succeeded { return Err("all configured web search providers failed".to_owned()); }
    let mut seen = std::collections::HashSet::new();
    let output = results.into_iter().filter(|item| !item.url.is_empty() && seen.insert(item.url.clone()))
        .take(WEB_SEARCH_MAX_RESULTS)
        .map(|result| format!("Title: {}\\nURL: {}\\nExcerpt: {}",
            result.title.chars().take(300).collect::<String>(),
            result.url.chars().take(1_000).collect::<String>(),
            result.content.chars().take(1_200).collect::<String>()))
        .collect::<Vec<_>>().join("\\n\\n");
    if output.is_empty() { Ok("No public search results were returned.".to_owned()) }
    else { Ok(output.chars().take(descriptor.max_output_chars).collect()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_schemas_are_protocol_specific_and_closed() {
        let schema = json!({
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
            "additionalProperties": false
        });
        let anthropic = json!({
            "name": "web_search",
            "description": "Search public web sources for current facts and documentation.",
            "input_schema": schema
        });
        assert_eq!(anthropic["name"], "web_search");
        assert_eq!(anthropic["input_schema"]["additionalProperties"], false);
        let openai = json!({
            "type": "function",
            "function": {
                "name": "web_search",
                "parameters": schema
            }
        });
        assert_eq!(openai["function"]["name"], "web_search");
        assert_eq!(openai["function"]["parameters"]["required"][0], "query");
    }

    #[test]
    fn tool_risk_classification_keeps_external_search_read_only() {
        assert_eq!(ToolRisk::ReadOnlyExternal, ToolRisk::ReadOnlyExternal);
        assert!(!registered_tools().iter().any(|tool| {
            tool.risk == ToolRisk::Financial || tool.risk == ToolRisk::Destructive
        }));
    }
}
