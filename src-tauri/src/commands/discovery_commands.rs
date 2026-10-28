use serde::Serialize;
use tauri::{AppHandle, State};

use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct SerialPortDto {
    /// OS port name (`COM3`, `/dev/ttyUSB0`, …).
    pub name: String,
    /// Human-readable type (USB serial, PCI, Bluetooth, …).
    pub port_type: String,
}

/// List serial/COM ports for VISCA Serial configuration.
#[tauri::command]
pub fn list_serial_ports() -> Result<Vec<SerialPortDto>, String> {
    let ports = serialport::available_ports().map_err(|e| format!("serialport error: {e}"))?;
    let mut list: Vec<SerialPortDto> = ports
        .into_iter()
        .map(|info| {
            let port_type = match &info.port_type {
                serialport::SerialPortType::UsbPort(usb) => {
                    let product = usb.product.as_deref().unwrap_or("USB serial");
                    let mfr = usb.manufacturer.as_deref().unwrap_or("");
                    if mfr.is_empty() {
                        format!("USB · {product}")
                    } else {
                        format!("USB · {mfr} {product}")
                    }
                }
                serialport::SerialPortType::PciPort => "PCI".into(),
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                serialport::SerialPortType::Unknown => "Unknown".into(),
            };
            SerialPortDto {
                name: info.port_name,
                port_type,
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

#[tauri::command]
pub fn start_discovery(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    timeout_ms: Option<u64>,
) -> Result<(), String> {
    let service = state
        .discovery_service
        .read()
        .map_err(|e| format!("lock error: {e}"))?;

    if service.is_running() {
        return Err("Discovery is already running".to_string());
    }

    service.start(app_handle, timeout_ms);
    Ok(())
}

#[tauri::command]
pub fn stop_discovery(state: State<'_, AppState>) -> Result<(), String> {
    let service = state
        .discovery_service
        .read()
        .map_err(|e| format!("lock error: {e}"))?;

    if !service.is_running() {
        return Err("Discovery is not running".to_string());
    }

    service.stop();
    Ok(())
}
