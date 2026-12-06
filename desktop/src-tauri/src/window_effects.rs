//! Cross-platform native translucent window material helpers (Windows Acrylic/Mica, macOS Vibrancy, Linux solid fallback).

use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Theme, WebviewWindow};

/// User-selectable desktop window backdrop material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WindowMaterial {
    Acrylic,
    Mica,
    Solid,
}

/// Platform backdrop capabilities reported to the React frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WindowMaterialCapabilities {
    pub(crate) platform: String,
    pub(crate) native_glass_supported: bool,
    pub(crate) default_material: WindowMaterial,
    pub(crate) supported_materials: Vec<WindowMaterial>,
}

/// Maps a resolved frontend color scheme (`"light"`, `"dark"`, `"system"`) to `tauri::Theme`.
pub(crate) fn parse_window_theme(resolved_scheme: Option<&str>) -> Option<Theme> {
    match resolved_scheme.map(str::trim) {
        Some("light") => Some(Theme::Light),
        Some("dark") => Some(Theme::Dark),
        _ => None,
    }
}

/// Returns the platform's supported native glass materials and default choice.
pub(crate) fn platform_capabilities() -> WindowMaterialCapabilities {
    #[cfg(target_os = "windows")]
    {
        WindowMaterialCapabilities {
            platform: "windows".to_owned(),
            native_glass_supported: true,
            default_material: WindowMaterial::Acrylic,
            supported_materials: vec![
                WindowMaterial::Acrylic,
                WindowMaterial::Mica,
                WindowMaterial::Solid,
            ],
        }
    }
    #[cfg(target_os = "macos")]
    {
        WindowMaterialCapabilities {
            platform: "macos".to_owned(),
            native_glass_supported: true,
            default_material: WindowMaterial::Mica,
            supported_materials: vec![
                WindowMaterial::Mica,
                WindowMaterial::Acrylic,
                WindowMaterial::Solid,
            ],
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        WindowMaterialCapabilities {
            platform: "linux".to_owned(),
            native_glass_supported: false,
            default_material: WindowMaterial::Solid,
            supported_materials: vec![WindowMaterial::Solid],
        }
    }
}

/// Applies the requested native backdrop material and optional theme polarity to `window`,
/// returning the effective material.
pub(crate) fn apply_window_material(
    window: &WebviewWindow,
    requested: WindowMaterial,
    resolved_scheme: Option<&str>,
) -> Result<WindowMaterial, String> {
    let _ = window.set_theme(parse_window_theme(resolved_scheme));

    #[cfg(target_os = "windows")]
    {
        let _ = window.set_effects(None);
        match requested {
            WindowMaterial::Acrylic => {
                let acrylic = EffectsBuilder::new().effect(Effect::Acrylic).build();
                if window.set_effects(Some(acrylic)).is_ok() {
                    return Ok(WindowMaterial::Acrylic);
                }
                let mica = EffectsBuilder::new().effect(Effect::Mica).build();
                if window.set_effects(Some(mica)).is_ok() {
                    return Ok(WindowMaterial::Mica);
                }
                let _ = window.set_effects(None);
                Ok(WindowMaterial::Solid)
            }
            WindowMaterial::Mica => {
                let mica = EffectsBuilder::new().effect(Effect::Mica).build();
                if window.set_effects(Some(mica)).is_ok() {
                    return Ok(WindowMaterial::Mica);
                }
                let acrylic = EffectsBuilder::new().effect(Effect::Acrylic).build();
                if window.set_effects(Some(acrylic)).is_ok() {
                    return Ok(WindowMaterial::Acrylic);
                }
                let _ = window.set_effects(None);
                Ok(WindowMaterial::Solid)
            }
            WindowMaterial::Solid => {
                window.set_effects(None).map_err(|e| e.to_string())?;
                Ok(WindowMaterial::Solid)
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        use tauri::window::EffectState;
        match requested {
            WindowMaterial::Mica => {
                let eff = EffectsBuilder::new()
                    .effect(Effect::Sidebar)
                    .state(EffectState::FollowsWindowActiveState)
                    .build();
                window.set_effects(Some(eff)).map_err(|e| e.to_string())?;
                Ok(WindowMaterial::Mica)
            }
            WindowMaterial::Acrylic => {
                let eff = EffectsBuilder::new()
                    .effect(Effect::HudWindow)
                    .state(EffectState::Active)
                    .build();
                window.set_effects(Some(eff)).map_err(|e| e.to_string())?;
                Ok(WindowMaterial::Acrylic)
            }
            WindowMaterial::Solid => {
                window.set_effects(None).map_err(|e| e.to_string())?;
                Ok(WindowMaterial::Solid)
            }
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = requested;
        Ok(WindowMaterial::Solid)
    }
}
