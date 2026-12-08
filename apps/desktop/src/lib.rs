use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    live_trading: bool,
    engine: &'static str,
    product: &'static str,
}

#[tauri::command]
fn app_status() -> AppStatus {
    AppStatus {
        live_trading: desk_engine::live_trading_enabled(),
        engine: desk_engine::build_label(),
        product: "Desk Terminal",
    }
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_status])
        .run(tauri::generate_context!())
        .expect("error while running Desk Terminal");
}
