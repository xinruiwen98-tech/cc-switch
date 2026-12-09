//! Accio Work bridge configuration.
//!
//! Accio Work has no provider config of its own; the local bridge reads a JSON
//! file describing the gateway and models. CC Switch stores one virtual
//! provider in that file so toggling a provider changes the OpenAI-compatible
//! endpoint the bridge forwards Accio's ADK requests to.

use crate::config::{atomic_write_private, get_home_dir};
use crate::error::AppError;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

static WRITE_LOCK: Mutex<()> = Mutex::new(());
pub(crate) const BRIDGE_PROVIDER_ID: &str = "accio-bridge";

pub(crate) fn data_dir() -> PathBuf {
    if let Some(dir) = crate::settings::get_override_dir(&crate::app_config::AppType::Accio) {
        return dir;
    }
    std::env::var_os("ACCIO_BRIDGE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(get_home_dir)
                .join("accio-magpie-bridge")
        })
}

pub(crate) fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

fn read(path: &Path) -> Result<Value, AppError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({
                "gateway": { "v1": "", "key": "" },
                "models": [],
                "port": 39832,
                "injectCatalog": true,
                "upstream": "https://phoenix-gw.alibaba.com"
            }))
        }
        Err(e) => return Err(AppError::io(path, e)),
    };
    serde_json::from_str(&text)
        .map_err(|_| AppError::Config("Invalid Accio bridge config.json".into()))
}

pub(crate) fn get_providers() -> Result<indexmap::IndexMap<String, Value>, AppError> {
    let doc = read(&config_path())?;
    let models = doc
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let gateway = doc
        .get("gateway")
        .cloned()
        .unwrap_or_else(|| json!({ "v1": "", "key": "" }));
    let mut out = indexmap::IndexMap::new();
    out.insert(
        BRIDGE_PROVIDER_ID.to_string(),
        json!({
            "provider": {
                "type": "openai-chat",
                "base_url": gateway.get("v1").and_then(Value::as_str).unwrap_or(""),
                "api_key": gateway.get("key").and_then(Value::as_str).unwrap_or(""),
            },
            "models": models,
        }),
    );
    Ok(out)
}

pub(crate) fn provider_key_exists(id: &str) -> Result<bool, AppError> {
    Ok(id == BRIDGE_PROVIDER_ID && config_path().exists())
}

pub(crate) fn write_config(value: &Value) -> Result<(), AppError> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|_| AppError::Config("Failed to serialize Accio bridge config".into()))?;
    atomic_write_private(&config_path(), &bytes)
}
