//! Tauri v2 desktop entry point wiring managed state, commands, and system tray.

mod commands;
mod image_cache;
mod tray;
mod window_effects;

use std::path::PathBuf;
use std::sync::Mutex;

use strata_desktop_core::adb::{AdbManager, SystemCommandRunner};
use strata_desktop_core::devices::DeviceStore;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// Shared Tauri application state guarding ADB tunnel manager and device persistence.
#[derive(Debug)]
pub(crate) struct AppState {
    pub(crate) adb: Mutex<AdbManager<SystemCommandRunner>>,
    pub(crate) store: Mutex<DeviceStore>,
}

/// Initializes and runs the Strata Desktop Tauri v2 application.
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_shell::init())
        .setup(|app| {
            let store_path = resolve_device_store_path(app);
            app.manage(AppState {
                adb: Mutex::new(AdbManager::system()),
                store: Mutex::new(DeviceStore::new(store_path)),
            });
            app.manage(image_cache::ImageCacheState::default());
            create_main_window(app)?;
            tray::setup_tray(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_adb_devices,
            commands::connect_adb_device,
            commands::disconnect_device,
            commands::forward_device_port,
            commands::list_port_forwards,
            commands::remove_port_forward,
            commands::load_saved_devices,
            commands::save_device_profile,
            commands::delete_device_profile,
            commands::probe_device_endpoint,
            commands::open_native_terminal,
            commands::open_vscode_remote,
            commands::list_local_ssh_pubkeys,
            commands::generate_local_ed25519_key,
            commands::upsert_local_ssh_config,
            commands::get_window_material_capabilities,
            commands::set_window_material,
            image_cache::get_image_cache_summary,
            image_cache::clear_image_cache,
            image_cache::open_image_cache_dir,
            image_cache::cancel_image_cache_job,
            image_cache::install_from_image_cache,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("strata-desktop exited with error: {err}");
    }
}

fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("Strata Desktop")
        .inner_size(1240.0, 820.0)
        .min_inner_size(920.0, 620.0)
        .resizable(true)
        .decorations(true);

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let builder = builder.transparent(true);

    let window = builder.build()?;
    let caps = window_effects::platform_capabilities();
    let _ = window_effects::apply_window_material(&window, caps.default_material, None);
    Ok(())
}

fn resolve_device_store_path(app: &tauri::App) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("strata-desktop"))
        .join("devices.json")
}
