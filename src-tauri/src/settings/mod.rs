use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

pub const STORE: &str = "workspace.json";

#[tauri::command]
pub fn settings_load(app: AppHandle) -> Result<Option<Value>, String> {
    Ok(app.store(STORE).map_err(|e| e.to_string())?.get("ui"))
}

#[tauri::command]
pub fn settings_save(app: AppHandle, value: Value) -> Result<(), String> {
    if value.to_string().len() > 1_048_576 {
        return Err("앱 설정이 저장할 수 있는 크기를 초과했습니다.".into());
    }
    let store = app.store(STORE).map_err(|e| e.to_string())?;
    store.set("ui", value);
    store.save().map_err(|e| e.to_string())
}
