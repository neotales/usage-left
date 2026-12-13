use serde_json::{Value, json};

/// JSON Schema (Draft 2020-12) for `usage-left --json` output.
pub fn schema_json() -> String {
    let schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://example.invalid/usage-left/schema.json",
        "title": "usage-left output envelope",
        "description": "Envelope emitted by `usage-left --json` (schema_version 1).",
        "type": "object",
        "oneOf": [
            {
                "required": ["schema_version", "fetched_at", "providers"],
                "properties": {
                    "schema_version": { "const": "1", "type": "string" },
                    "fetched_at": { "type": "string", "format": "date-time" },
                    "providers": {
                        "type": "array",
                        "items": { "$ref": "#/$defs/ProviderReport" }
                    }
                }
            },
            {
                "required": ["schema_version", "fetched_at", "provider", "status"],
                "properties": {
                    "schema_version": { "const": "1", "type": "string" },
                    "fetched_at": { "type": "string", "format": "date-time" },
                    "provider": { "$ref": "#/$defs/ProviderId" },
                    "status": { "$ref": "#/$defs/ProviderStatus" }
                }
            }
        ],
        "properties": {
            "schema_version": { "const": "1", "type": "string" },
            "fetched_at": { "type": "string", "format": "date-time" },
            "providers": {
                "type": "array",
                "items": { "$ref": "#/$defs/ProviderReport" }
            },
            "provider": { "$ref": "#/$defs/ProviderId" },
            "status": { "$ref": "#/$defs/ProviderStatus" }
        },
        "additionalProperties": true,
        "$defs": defs()
    });
    serde_json::to_string_pretty(&schema).unwrap_or_else(|_| Value::Null.to_string())
}

fn defs() -> Value {
    json!({
        "ProviderReport": {
            "type": "object",
            "required": ["provider", "status", "fetched_at"],
            "properties": {
                "provider": { "$ref": "#/$defs/ProviderId" },
                "status": { "$ref": "#/$defs/ProviderStatus" },
                "source": { "type": ["string", "null"] },
                "plan": { "type": ["string", "null"] },
                "windows": {
                    "type": "array",
                    "items": { "$ref": "#/$defs/UsageWindow" }
                },
                "budgets": {
                    "type": "array",
                    "items": { "$ref": "#/$defs/BudgetInfo" }
                },
                "balance": { "anyOf": [{ "$ref": "#/$defs/BalanceInfo" }, { "type": "null" }] },
                "notes": { "type": "array", "items": { "type": "string" } },
                "error": { "type": ["string", "null"] },
                "raw": { "description": "Sanitized raw upstream JSON (only with --raw)." },
                "fetched_at": { "type": "string", "format": "date-time" }
            },
            "additionalProperties": true
        },
        "ProviderId": {
            "type": "string",
            "enum": [
                "opencode-go", "opencode-console", "gemini", "openai", "xai",
                "claude", "cursor", "copilot", "openrouter", "deepseek"
            ]
        },
        "ProviderStatus": {
            "type": "string",
            "enum": ["ok", "not-configured", "token-expired", "error"]
        },
        "WindowKind": {
            "description": "Window duration kind; may be a named string or an object with a Custom seconds value.",
            "anyOf": [
                { "type": "string", "enum": ["hourly", "five-hour", "daily", "weekly", "monthly", "budget"] },
                { "type": "object" }
            ]
        },
        "UsageWindow": {
            "type": "object",
            "required": ["id", "label", "kind", "remaining_percent", "used_percent", "limited"],
            "properties": {
                "id": { "type": "string" },
                "label": { "type": "string" },
                "group": { "type": ["string", "null"] },
                "kind": { "$ref": "#/$defs/WindowKind" },
                "remaining_percent": { "type": "number", "minimum": 0, "maximum": 100 },
                "used_percent": { "type": "number", "minimum": 0, "maximum": 100 },
                "limited": { "type": "boolean" },
                "resets_at": { "type": ["string", "null"], "format": "date-time" },
                "detail": { "type": ["string", "null"] }
            },
            "additionalProperties": true
        },
        "BudgetInfo": {
            "type": "object",
            "required": ["id", "label", "spent_usd", "limit_usd", "remaining_usd"],
            "properties": {
                "id": { "type": "string" },
                "label": { "type": "string" },
                "spent_usd": { "type": "number" },
                "limit_usd": { "type": "number" },
                "remaining_usd": { "type": "number" },
                "resets_at": { "type": ["string", "null"], "format": "date-time" }
            },
            "additionalProperties": true
        },
        "BalanceInfo": {
            "type": "object",
            "required": ["mode", "balance_usd"],
            "properties": {
                "mode": { "type": "string" },
                "balance_usd": { "type": "number" },
                "available_usd": { "type": ["number", "null"] },
                "credit_limit_usd": { "type": ["number", "null"] }
            },
            "additionalProperties": true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_is_valid_json_with_markers() {
        let out = schema_json();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v["$schema"].as_str().unwrap().contains("2020-12"));
        assert_eq!(v["properties"]["schema_version"]["const"], "1");
        assert!(out.contains("schema_version"));
        assert!(v["$defs"]["ProviderReport"]["properties"]["windows"].is_object());
    }
}
