mod windows;

use serde::Serialize;
use tauri::Manager;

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
        .invoke_handler(tauri::generate_handler![
            app_status,
            windows::window_context,
            windows::windows_list,
            windows::window_open_detached,
            windows::window_focus,
            windows::window_close,
            windows::windows_reset_layout,
            windows::windows_save_layout,
            windows::links_publish
        ])
        .setup(|app| {
            let path = windows::layout_path(app.handle());
            app.manage(windows::WindowState::new(path));
            windows::restore_on_startup(app.handle());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Desk Terminal")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent { label, event, .. } => {
                windows::handle_window_event(app, &label, &event);
            }
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                if app.try_state::<windows::WindowState>().is_some() {
                    windows::save_on_exit(app);
                }
            }
            _ => {}
        });
}
