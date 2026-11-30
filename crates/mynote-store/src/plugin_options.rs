//! Persistent non-secret `<data_dir>/plugin_options.json` (`schema_version = 1`) and
//! OS credential store `PluginOptionKind::Secret` integration (`docs/official-plugins-spec.md` §2.3, D12).
//!
//! Security & integrity invariants:
//! - Non-secret options (`String` | `Number` | `Boolean`) are validated against `PluginManifestV1.options`
//!   and persisted atomically via `write_atomic_0600` (`0600` on Unix, current-user Protected NTFS DACL on Windows).
//! - Any attempt to write a `PluginOptionKind::Secret` key into `plugin_options.json` is hard-rejected
//!   with `ErrorCode::InvalidArgument`.
//! - Unknown keys, `Secret` keys, or mistyped values manually injected into `plugin_options.json` on disk
//!   are ignored with a warning on `stderr` rather than surfaced or passed to plugins.
//! - `Secret` values live exclusively in `credentials::{save_plugin_secret, load_plugin_secret, delete_plugin_secret}`,
//!   held in `Zeroizing<String>`, never echoed in any DTO/CLI/HTTP response, and merged ONLY in the local Tier 1 host.

use crate::credentials::{delete_plugin_secret, load_plugin_secret, save_plugin_secret, write_atomic_0600};
use crate::store::ensure_private_dir;
use mynote_core::error::{CoreError, ErrorCode};
use mynote_core::plugin::{PluginId, PluginManifestV1, PluginOptionDef, PluginOptionKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, Zeroizing};

pub const PLUGIN_OPTIONS_SCHEMA_VERSION: u32 = 1;
pub const PLUGIN_OPTIONS_FILE_NAME: &str = "plugin_options.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PluginOptionsFile {
    schema_version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

impl Default for PluginOptionsFile {
    fn default() -> Self {
        Self {
            schema_version: PLUGIN_OPTIONS_SCHEMA_VERSION,
            plugins: BTreeMap::new(),
        }
    }
}

/// Redacted option state returned by `mynote ext config` and `GET / PUT /v1/local/plugins/:id/options`.
/// Never contains `secret` plaintext values (`docs/official-plugins-spec.md` §2.3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginOptionsViewDto {
    pub plugin_id: String,
    pub schema: Vec<PluginOptionDef>,
    pub values: BTreeMap<String, serde_json::Value>,
    pub effective_values: BTreeMap<String, serde_json::Value>,
    pub configured_secrets: Vec<String>,
}

/// RAII wrapper around `BTreeMap<String, serde_json::Value>` that zeroizes every string value on drop
/// so merged `PluginOptionKind::Secret` credentials are scrubbed from host memory immediately after invocation.
#[derive(Debug, Default)]
pub struct ZeroizingArgsMap(BTreeMap<String, serde_json::Value>);

impl ZeroizingArgsMap {
    pub fn new(inner: BTreeMap<String, serde_json::Value>) -> Self {
        Self(inner)
    }

    pub fn clone_and_zeroize_strings(mut map: BTreeMap<String, serde_json::Value>) {
        zeroize_json_map(&mut map);
    }
}

impl Deref for ZeroizingArgsMap {
    type Target = BTreeMap<String, serde_json::Value>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for ZeroizingArgsMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Drop for ZeroizingArgsMap {
    fn drop(&mut self) {
        zeroize_json_map(&mut self.0);
    }
}

pub fn zeroize_json_value(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::String(s) => s.zeroize(),
        serde_json::Value::Array(items) => {
            for item in items {
                zeroize_json_value(item);
            }
        }
        serde_json::Value::Object(obj) => {
            for (_, v) in obj.iter_mut() {
                zeroize_json_value(v);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

pub fn zeroize_json_map(map: &mut BTreeMap<String, serde_json::Value>) {
    for val in map.values_mut() {
        zeroize_json_value(val);
    }
}

pub fn plugin_options_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PLUGIN_OPTIONS_FILE_NAME)
}

fn sanitized_schema(defs: &[PluginOptionDef]) -> Vec<PluginOptionDef> {
    defs.iter()
        .map(|opt| {
            let mut clean = opt.clone();
            if clean.kind == PluginOptionKind::Secret {
                clean.default = None;
            }
            clean
        })
        .collect()
}

fn value_matches_non_secret_kind(kind: PluginOptionKind, val: &serde_json::Value) -> bool {
    match kind {
        PluginOptionKind::String => val.is_string(),
        PluginOptionKind::Boolean => val.is_boolean(),
        PluginOptionKind::Number => val.is_number() && val.as_f64().is_some_and(f64::is_finite),
        PluginOptionKind::Secret => false,
    }
}

fn read_raw_options_file(data_dir: &Path) -> Result<PluginOptionsFile, CoreError> {
    let path = plugin_options_path(data_dir);
    if !path.exists() {
        return Ok(PluginOptionsFile::default());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("cannot read '{}': {e}", path.display()),
            "Check file permissions on plugin_options.json",
        )
    })?;
    let parsed: PluginOptionsFile = serde_json::from_str(&raw).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("corrupt '{}': {e}", path.display()),
            "Fix or remove malformed plugin_options.json",
        )
    })?;
    if parsed.schema_version != PLUGIN_OPTIONS_SCHEMA_VERSION {
        return Err(CoreError::new(
            ErrorCode::IntegrityError,
            format!(
                "unsupported plugin_options.json schema_version {} (expected {PLUGIN_OPTIONS_SCHEMA_VERSION})",
                parsed.schema_version
            ),
            "Upgrade mynote or migrate plugin_options.json",
        ));
    }
    Ok(parsed)
}

fn write_raw_options_file(data_dir: &Path, file: &PluginOptionsFile) -> Result<(), CoreError> {
    ensure_private_dir(data_dir)?;
    let mut bytes = serde_json::to_vec_pretty(file).map_err(|e| {
        CoreError::new(
            ErrorCode::IntegrityError,
            format!("failed serializing plugin_options.json: {e}"),
            "Check option JSON values",
        )
    })?;
    bytes.push(b'\n');
    write_atomic_0600(&plugin_options_path(data_dir), &bytes)
}

fn filter_persisted_for_manifest(
    plugin_id: &PluginId,
    defs: &[PluginOptionDef],
    raw_map: &BTreeMap<String, serde_json::Value>,
    emit_warnings: bool,
) -> BTreeMap<String, serde_json::Value> {
    let mut clean = BTreeMap::new();
    for (k, v) in raw_map {
        let Some(def) = defs.iter().find(|o| o.key == *k) else {
            if emit_warnings {
                let _ = writeln!(
                    std::io::stderr(),
                    "warning: ignoring unknown option '{k}' for plugin '{plugin_id}' in {PLUGIN_OPTIONS_FILE_NAME}"
                );
            }
            continue;
        };
        if def.kind == PluginOptionKind::Secret {
            if emit_warnings {
                let _ = writeln!(
                    std::io::stderr(),
                    "warning: ignoring forbidden secret option '{k}' for plugin '{plugin_id}' found in plaintext {PLUGIN_OPTIONS_FILE_NAME}"
                );
            }
            continue;
        }
        if !value_matches_non_secret_kind(def.kind, v) {
            if emit_warnings {
                let _ = writeln!(
                    std::io::stderr(),
                    "warning: ignoring mistyped option '{k}' for plugin '{plugin_id}' in {PLUGIN_OPTIONS_FILE_NAME} (expected {:?})",
                    def.kind
                );
            }
            continue;
        }
        clean.insert(k.clone(), v.clone());
    }
    clean
}

/// Validate a single non-secret option write against `manifest.options`.
/// Hard-rejects `PluginOptionKind::Secret` keys, unknown keys, and type/finiteness mismatches with `INVALID_ARGUMENT`.
pub fn validate_non_secret_option_value(
    plugin_id: &PluginId,
    defs: &[PluginOptionDef],
    key: &str,
    val: &serde_json::Value,
) -> Result<(), CoreError> {
    let trimmed_key = key.trim();
    let Some(def) = defs.iter().find(|o| o.key == trimmed_key) else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unknown option '{trimmed_key}' for plugin '{plugin_id}'"),
            format!("Run 'mynote ext config {plugin_id} --json' to inspect declared options"),
        ));
    };
    if def.kind == PluginOptionKind::Secret {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "option '{trimmed_key}' on plugin '{plugin_id}' has kind = 'secret' and cannot be stored in {PLUGIN_OPTIONS_FILE_NAME}"
            ),
            format!(
                "Use 'mynote ext config {plugin_id} --set-secret {trimmed_key}' to store secrets in the OS credential store"
            ),
        ));
    }
    if !value_matches_non_secret_kind(def.kind, val) {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "invalid value for option '{trimmed_key}' on plugin '{plugin_id}': expected finite {:?}, got {val}",
                def.kind
            ),
            format!("Pass a valid {:?} value for '{trimmed_key}'", def.kind),
        ));
    }
    Ok(())
}

/// Parse a CLI `--set <key=val>` argument strictly against `manifest.options` (`docs/official-plugins-spec.md` §2.3).
pub fn parse_cli_option_set_arg(
    manifest: &PluginManifestV1,
    raw_pair: &str,
) -> Result<(String, serde_json::Value), CoreError> {
    let Some((raw_k, raw_v)) = raw_pair.split_once('=') else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid --set '{raw_pair}': expected KEY=VAL"),
            format!(
                "Pass non-secret options as 'mynote ext config {} --set key=value'",
                manifest.id
            ),
        ));
    };
    let key = raw_k.trim();
    if key.is_empty() {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("invalid --set '{raw_pair}': option key cannot be empty"),
            format!(
                "Pass non-secret options as 'mynote ext config {} --set key=value'",
                manifest.id
            ),
        ));
    }
    let Some(def) = manifest.options.iter().find(|o| o.key == key) else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("unknown option '{key}' for plugin '{}'", manifest.id),
            format!(
                "Run 'mynote ext config {} --json' to inspect declared options",
                manifest.id
            ),
        ));
    };
    if def.kind == PluginOptionKind::Secret {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!(
                "refusing '--set {key}=...' because '{key}' is a secret option on plugin '{}'",
                manifest.id
            ),
            format!(
                "Use 'mynote ext config {} --set-secret {key}' so secrets never enter shell history or process argv",
                manifest.id
            ),
        ));
    }
    let parsed_val = match def.kind {
        PluginOptionKind::Boolean => match raw_v {
            "true" => serde_json::Value::Bool(true),
            "false" => serde_json::Value::Bool(false),
            _ => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!(
                        "invalid boolean value '{raw_v}' for option '{key}' on plugin '{}' (expected 'true' or 'false')",
                        manifest.id
                    ),
                    format!("Pass --set {key}=true or --set {key}=false"),
                ));
            }
        },
        PluginOptionKind::Number => {
            if let Ok(i) = raw_v.parse::<i64>() {
                serde_json::Value::Number(i.into())
            } else {
                match serde_json::from_str::<serde_json::Value>(raw_v) {
                    Ok(serde_json::Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => {
                        serde_json::Value::Number(n)
                    }
                    _ => {
                        return Err(CoreError::new(
                            ErrorCode::InvalidArgument,
                            format!(
                                "invalid finite number '{raw_v}' for option '{key}' on plugin '{}'",
                                manifest.id
                            ),
                            format!("Pass a finite numeric literal for --set {key}=<number>"),
                        ));
                    }
                }
            }
        }
        PluginOptionKind::String => serde_json::Value::String(raw_v.to_string()),
        PluginOptionKind::Secret => unreachable!("handled above"),
    };
    validate_non_secret_option_value(&manifest.id, &manifest.options, key, &parsed_val)?;
    Ok((key.to_string(), parsed_val))
}

/// Load validated persisted non-secret options for `manifest` from `<data_dir>/plugin_options.json`.
pub fn load_persisted_plugin_options(
    data_dir: &Path,
    manifest: &PluginManifestV1,
) -> Result<BTreeMap<String, serde_json::Value>, CoreError> {
    let file = read_raw_options_file(data_dir)?;
    let Some(raw_map) = file.plugins.get(manifest.id.as_str()) else {
        return Ok(BTreeMap::new());
    };
    Ok(filter_persisted_for_manifest(
        &manifest.id,
        &manifest.options,
        raw_map,
        true,
    ))
}

/// Return the list of declared `PluginOptionKind::Secret` keys that currently have a non-empty secret
/// stored in the OS credential store / local fallback for `(data_dir, manifest.id)`.
/// Secret values are immediately zeroized and never returned.
pub fn configured_plugin_secrets(
    data_dir: &Path,
    manifest: &PluginManifestV1,
) -> Result<Vec<String>, CoreError> {
    let mut keys = Vec::new();
    for opt in &manifest.options {
        if opt.kind != PluginOptionKind::Secret {
            continue;
        }
        if let Some(sec) = load_plugin_secret(data_dir, manifest.id.as_str(), &opt.key)? {
            if !sec.is_empty() {
                keys.push(opt.key.clone());
            }
        }
    }
    Ok(keys)
}

/// Build the redacted `PluginOptionsViewDto` (`{ plugin_id, schema, values, effective_values, configured_secrets }`).
pub fn inspect_plugin_options(
    data_dir: &Path,
    manifest: &PluginManifestV1,
) -> Result<PluginOptionsViewDto, CoreError> {
    let schema = sanitized_schema(&manifest.options);
    let values = load_persisted_plugin_options(data_dir, manifest)?;
    let mut effective_values = BTreeMap::new();
    for opt in &manifest.options {
        if opt.kind == PluginOptionKind::Secret {
            continue;
        }
        if let Some(ref d) = opt.default {
            effective_values.insert(opt.key.clone(), d.clone());
        }
    }
    for (k, v) in &values {
        effective_values.insert(k.clone(), v.clone());
    }
    let configured_secrets = configured_plugin_secrets(data_dir, manifest)?;
    Ok(PluginOptionsViewDto {
        plugin_id: manifest.id.to_string(),
        schema,
        values,
        effective_values,
        configured_secrets,
    })
}

/// Atomically validate and apply updates to `<data_dir>/plugin_options.json` and OS credential store secrets.
/// Guarantees zero side effects if any key/type/secret check fails.
pub fn apply_plugin_options_update(
    data_dir: &Path,
    manifest: &PluginManifestV1,
    set_values: &BTreeMap<String, serde_json::Value>,
    set_secrets: &BTreeMap<String, Zeroizing<String>>,
    unset_keys: &[String],
) -> Result<PluginOptionsViewDto, CoreError> {
    for (k, v) in set_values {
        validate_non_secret_option_value(&manifest.id, &manifest.options, k, v)?;
    }

    for (raw_k, sec_val) in set_secrets {
        let k = raw_k.trim();
        let Some(def) = manifest.options.iter().find(|o| o.key == k) else {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("unknown secret option '{k}' for plugin '{}'", manifest.id),
                format!(
                    "Run 'mynote ext config {} --json' to inspect declared options",
                    manifest.id
                ),
            ));
        };
        if def.kind != PluginOptionKind::Secret {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "option '{k}' on plugin '{}' has kind = {:?}, not 'secret'",
                    manifest.id, def.kind
                ),
                format!("Use --set {k}=<value> (or 'values' in PUT /options) for non-secret options"),
            ));
        }
        if sec_val.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("secret option '{k}' on plugin '{}' cannot be empty", manifest.id),
                format!("Provide a non-empty secret or include '{k}' in unset"),
            ));
        }
    }

    let mut non_secret_unsets = Vec::new();
    let mut secret_unsets = Vec::new();
    for raw_k in unset_keys {
        let k = raw_k.trim();
        let Some(def) = manifest.options.iter().find(|o| o.key == k) else {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("cannot unset unknown option '{k}' for plugin '{}'", manifest.id),
                format!(
                    "Run 'mynote ext config {} --json' to inspect declared options",
                    manifest.id
                ),
            ));
        };
        if def.kind == PluginOptionKind::Secret {
            secret_unsets.push(def.key.clone());
        } else {
            non_secret_unsets.push(def.key.clone());
        }
    }

    if !set_values.is_empty() || !non_secret_unsets.is_empty() {
        let mut file = read_raw_options_file(data_dir)?;
        let mut plugin_map = file
            .plugins
            .remove(manifest.id.as_str())
            .map(|raw_m| filter_persisted_for_manifest(&manifest.id, &manifest.options, &raw_m, false))
            .unwrap_or_default();
        for k in &non_secret_unsets {
            plugin_map.remove(k);
        }
        for (k, v) in set_values {
            plugin_map.insert(k.trim().to_string(), v.clone());
        }
        if !plugin_map.is_empty() {
            file.plugins.insert(manifest.id.to_string(), plugin_map);
        }
        write_raw_options_file(data_dir, &file)?;
    }

    for k in &secret_unsets {
        delete_plugin_secret(data_dir, manifest.id.as_str(), k);
    }
    for (raw_k, sec_val) in set_secrets {
        save_plugin_secret(data_dir, manifest.id.as_str(), raw_k.trim(), sec_val.as_str())?;
    }

    inspect_plugin_options(data_dir, manifest)
}

/// Purge persisted non-secret options and declared OS credential store secrets for `plugin_id`.
pub fn purge_plugin_options(
    data_dir: &Path,
    plugin_id: &PluginId,
    secret_keys: &[String],
) -> Result<(), CoreError> {
    let path = plugin_options_path(data_dir);
    if path.exists() {
        let mut file = read_raw_options_file(data_dir)?;
        if file.plugins.remove(plugin_id.as_str()).is_some() {
            write_raw_options_file(data_dir, &file)?;
        }
    }
    for k in secret_keys {
        delete_plugin_secret(data_dir, plugin_id.as_str(), k);
    }
    Ok(())
}

/// Merge plugin arguments for local Tier 1 host execution ONLY (`docs/official-plugins-spec.md` §2.3 item 4):
/// `manifest.options[*].default < plugin_options.json + OS credential store secrets < caller_args`.
///
/// Tier 2 browser Web Workers NEVER call this function and NEVER receive OS credential store secrets.
pub fn merge_tier1_invocation_args(
    data_dir: Option<&Path>,
    manifest: &PluginManifestV1,
    caller_args: &BTreeMap<String, serde_json::Value>,
) -> Result<ZeroizingArgsMap, CoreError> {
    let mut merged = BTreeMap::new();
    for opt in &manifest.options {
        if opt.kind == PluginOptionKind::Secret {
            continue;
        }
        if let Some(ref d) = opt.default {
            merged.insert(opt.key.clone(), d.clone());
        }
    }

    if let Some(dir) = data_dir {
        let persisted = load_persisted_plugin_options(dir, manifest)?;
        for (k, v) in persisted {
            merged.insert(k, v);
        }
        for opt in &manifest.options {
            if opt.kind != PluginOptionKind::Secret {
                continue;
            }
            if let Some(sec) = load_plugin_secret(dir, manifest.id.as_str(), &opt.key)? {
                if !sec.is_empty() {
                    if let Some(mut prev) =
                        merged.insert(opt.key.clone(), serde_json::Value::String((*sec).clone()))
                    {
                        zeroize_json_value(&mut prev);
                    }
                }
            }
        }
    }

    for (k, v) in caller_args {
        if let Some(mut prev) = merged.insert(k.clone(), v.clone()) {
            zeroize_json_value(&mut prev);
        }
    }

    Ok(ZeroizingArgsMap::new(merged))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PluginManifestV1 {
        PluginManifestV1::from_toml_str(
            r#"schema_version = 1
id = "query-runner"
name = "Query Runner"
version = "0.1.0"
slots = ["command"]
runtime = "exec"
scopes = ["block:read", "block:insert"]

[entry]
launcher = "python"
script = "main.py"

[[options]]
key = "allow_private_network"
kind = "boolean"
default = false

[[options]]
key = "max_sql_rows"
kind = "number"
default = 200

[[options]]
key = "sql_db_path"
kind = "string"
default = ":memory:"

[[options]]
key = "bearer_token"
kind = "secret"

[[contributes.commands]]
id = "run-sql"
title = "Run SQL"
"#,
        )
        .unwrap()
    }

    #[test]
    fn plugin_options_json_enforces_types_permissions_secret_ban_and_three_tier_precedence() {
        let mut rnd = [0u8; 8];
        getrandom::fill(&mut rnd).unwrap();
        let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        let data_dir = std::env::temp_dir().join(format!("mynote-popt-{hex}"));
        let manifest = sample_manifest();

        // 1. Fresh dir: defaults populated, zero files written
        let init_view = inspect_plugin_options(&data_dir, &manifest).unwrap();
        assert!(init_view.values.is_empty());
        assert!(init_view.configured_secrets.is_empty());
        assert_eq!(
            init_view.effective_values.get("allow_private_network"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            init_view.effective_values.get("max_sql_rows"),
            Some(&serde_json::json!(200))
        );
        assert_eq!(
            init_view.effective_values.get("sql_db_path"),
            Some(&serde_json::json!(":memory:"))
        );
        assert!(!init_view.effective_values.contains_key("bearer_token"));
        assert!(!plugin_options_path(&data_dir).exists());

        // 2. CLI `--set` parser enforces finite numbers, exact booleans, verbatim strings, and secret rejection
        assert_eq!(
            parse_cli_option_set_arg(&manifest, "allow_private_network=true").unwrap(),
            ("allow_private_network".to_string(), serde_json::json!(true))
        );
        assert_eq!(
            parse_cli_option_set_arg(&manifest, "max_sql_rows=500").unwrap(),
            ("max_sql_rows".to_string(), serde_json::json!(500))
        );
        assert_eq!(
            parse_cli_option_set_arg(&manifest, "sql_db_path=12345").unwrap(),
            ("sql_db_path".to_string(), serde_json::json!("12345"))
        );
        for bad in [
            "bearer_token=s3cr3t",
            "allow_private_network=yes",
            "max_sql_rows=NaN",
            "max_sql_rows=Infinity",
            "max_sql_rows=abc",
            "unknown_key=1",
            "missing_equals",
        ] {
            assert_eq!(
                parse_cli_option_set_arg(&manifest, bad).unwrap_err().code(),
                ErrorCode::InvalidArgument,
                "expected InvalidArgument for '{bad}'"
            );
        }

        // 3. Hard-reject writing secret key via `set_values` or mistyped value; zero disk mutation
        let mut bad_vals = BTreeMap::new();
        bad_vals.insert("bearer_token".to_string(), serde_json::json!("FORBIDDEN"));
        assert_eq!(
            apply_plugin_options_update(&data_dir, &manifest, &bad_vals, &BTreeMap::new(), &[])
                .unwrap_err()
                .code(),
            ErrorCode::InvalidArgument
        );
        assert!(!plugin_options_path(&data_dir).exists());

        // 4. Valid update writes 0600 / Windows private NTFS DACL `plugin_options.json` + OS secret
        let mut set_vals = BTreeMap::new();
        set_vals.insert("allow_private_network".to_string(), serde_json::json!(true));
        set_vals.insert("max_sql_rows".to_string(), serde_json::json!(50));
        let mut set_secs = BTreeMap::new();
        set_secs.insert(
            "bearer_token".to_string(),
            Zeroizing::new("tok_SECRET_CANARY_99".to_string()),
        );
        let updated = apply_plugin_options_update(&data_dir, &manifest, &set_vals, &set_secs, &[]).unwrap();
        assert_eq!(updated.configured_secrets, vec!["bearer_token".to_string()]);
        assert_eq!(updated.values.get("max_sql_rows"), Some(&serde_json::json!(50)));
        assert_eq!(
            updated.effective_values.get("sql_db_path"),
            Some(&serde_json::json!(":memory:"))
        );
        let view_serialized = serde_json::to_string(&updated).unwrap();
        assert!(!view_serialized.contains("tok_SECRET_CANARY_99"));

        let opt_path = plugin_options_path(&data_dir);
        let disk_raw = std::fs::read_to_string(&opt_path).unwrap();
        assert!(!disk_raw.contains("tok_SECRET_CANARY_99"));
        assert!(!disk_raw.contains("bearer_token"));
        let disk_json: serde_json::Value = serde_json::from_str(&disk_raw).unwrap();
        assert_eq!(disk_json["schema_version"], 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&opt_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "plugin_options.json must have 0600 mode");
        }
        #[cfg(windows)]
        {
            let sddl = crate::credentials::inspect_windows_file_dacl_sddl(&opt_path).unwrap();
            assert!(sddl.contains("D:P"));
            assert!(!sddl.contains(";WD)"));
        }

        // 5. Three-tier merge precedence: defaults < persisted + secret < caller_args
        let merged_persisted =
            merge_tier1_invocation_args(Some(&data_dir), &manifest, &BTreeMap::new()).unwrap();
        assert_eq!(
            merged_persisted.get("sql_db_path"),
            Some(&serde_json::json!(":memory:"))
        );
        assert_eq!(merged_persisted.get("max_sql_rows"), Some(&serde_json::json!(50)));
        assert_eq!(
            merged_persisted.get("bearer_token"),
            Some(&serde_json::json!("tok_SECRET_CANARY_99"))
        );

        let mut caller_override = BTreeMap::new();
        caller_override.insert("max_sql_rows".to_string(), serde_json::json!(10));
        caller_override.insert("bearer_token".to_string(), serde_json::json!("tok_CALLER_ONCE"));
        let merged_override =
            merge_tier1_invocation_args(Some(&data_dir), &manifest, &caller_override).unwrap();
        assert_eq!(merged_override.get("max_sql_rows"), Some(&serde_json::json!(10)));
        assert_eq!(
            merged_override.get("bearer_token"),
            Some(&serde_json::json!("tok_CALLER_ONCE"))
        );

        // 6. Disk tampering: hand-injected secret, unknown key, and mistyped value must be ignored
        std::fs::write(
            &opt_path,
            r#"{
  "schema_version": 1,
  "plugins": {
    "query-runner": {
      "max_sql_rows": 75,
      "allow_private_network": "not-a-bool",
      "bearer_token": "HAND_STUFFED_DISK_SECRET",
      "rogue_unknown": 999
    }
  }
}"#,
        )
        .unwrap();
        let after_tamper = inspect_plugin_options(&data_dir, &manifest).unwrap();
        assert_eq!(
            after_tamper.values.get("max_sql_rows"),
            Some(&serde_json::json!(75))
        );
        assert!(!after_tamper.values.contains_key("allow_private_network"));
        assert_eq!(
            after_tamper.effective_values.get("allow_private_network"),
            Some(&serde_json::json!(false))
        );
        assert!(!after_tamper.values.contains_key("bearer_token"));
        assert!(!after_tamper.effective_values.contains_key("bearer_token"));
        assert!(!after_tamper.values.contains_key("rogue_unknown"));

        // 7. Unset resets non-secret to default and removes secret from OS credential store
        let after_unset = apply_plugin_options_update(
            &data_dir,
            &manifest,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &["max_sql_rows".to_string(), "bearer_token".to_string()],
        )
        .unwrap();
        assert!(after_unset.values.is_empty());
        assert_eq!(
            after_unset.effective_values.get("max_sql_rows"),
            Some(&serde_json::json!(200))
        );
        assert!(after_unset.configured_secrets.is_empty());
        assert!(load_plugin_secret(&data_dir, "query-runner", "bearer_token")
            .unwrap()
            .is_none());

        let _ = std::fs::remove_dir_all(&data_dir);
    }
}
