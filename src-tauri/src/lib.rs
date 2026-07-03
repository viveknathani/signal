mod runtime;
mod state;
mod storage;
pub mod types;

use runtime::build_runtime;
use runtime::RuntimeHandle;
use state::AppState;
use tauri::Manager;

#[tauri::command]
async fn get_initial_state(runtime: tauri::State<'_, RuntimeHandle>) -> Result<AppState, String> {
    Ok(runtime.snapshot().await)
}

#[tauri::command]
async fn set_selected_interface(
    interface_id: String,
    runtime: tauri::State<'_, RuntimeHandle>,
) -> Result<(), String> {
    runtime.set_selected_interface(interface_id).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let runtime = build_runtime(app.handle().clone())
                .map_err(|err| -> Box<dyn std::error::Error> { Box::new(err) })?;
            app.manage(runtime);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            set_selected_interface
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
