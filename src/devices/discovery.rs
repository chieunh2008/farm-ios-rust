use tokio::process::Command;

use crate::types::DeviceIdentity;

/// Quét các thiết bị iOS đang cắm qua USB (hỗ trợ macOS `xcrun xctrace` và Linux/macOS `idevice_id`).
pub async fn discover_connected_devices() -> Vec<DeviceIdentity> {
    // 1. Thử `idevice_id -l` (libimobiledevice - chạy được trên cả Linux & macOS)
    if let Ok(output) = Command::new("idevice_id").arg("-l").output().await {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut devices = Vec::new();
            for line in stdout.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let udid = line.to_string();
                let name = query_ideviceinfo(&udid, "DeviceName")
                    .await
                    .unwrap_or_else(|| format!("iPhone ({})", &udid[..udid.len().min(8)]));
                let os_version = query_ideviceinfo(&udid, "ProductVersion").await;
                let product_type = query_ideviceinfo(&udid, "ProductType").await;
                devices.push(DeviceIdentity {
                    udid,
                    name,
                    os_version,
                    product_type,
                });
            }
            if !devices.is_empty() {
                return devices;
            }
        }
    }

    // 2. Thử `xcrun xctrace list devices` (macOS + Xcode)
    if let Ok(output) = Command::new("xcrun")
        .args(["xctrace", "list", "devices"])
        .output()
        .await
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            return parse_xctrace_devices(&stdout);
        }
    }

    Vec::new()
}

async fn query_ideviceinfo(udid: &str, key: &str) -> Option<String> {
    let out = Command::new("ideviceinfo")
        .args(["-u", udid, "-k", key])
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

/// Phân tích đầu ra của `xcrun xctrace list devices` để lấy iPhone thật (bỏ qua Simulator & Mac).
pub fn parse_xctrace_devices(stdout: &str) -> Vec<DeviceIdentity> {
    let mut devices = Vec::new();
    let mut in_devices_section = false;

    for raw in stdout.lines() {
        let line = raw.trim();
        if line.starts_with("== Devices ==") {
            in_devices_section = true;
            continue;
        }
        if line.starts_with("== ") {
            in_devices_section = false;
            continue;
        }
        if !in_devices_section || line.is_empty() {
            continue;
        }
        // Format: "iPhone 8 (17.4.1) (00008020-001234567890002E)"
        if let Some(last_open) = line.rfind('(') {
            if let Some(last_close) = line.rfind(')') {
                if last_close > last_open {
                    let udid = line[last_open + 1..last_close].trim();
                    let before = line[..last_open].trim();
                    // Bỏ qua máy Mac host (UDID dạng UUID có 4 dấu gạch nối)
                    if udid.matches('-').count() >= 4 || before.contains("Mac") {
                        continue;
                    }
                    let (name, os_version) = if let Some(ver_open) = before.rfind('(') {
                        if let Some(ver_close) = before.rfind(')') {
                            if ver_close > ver_open {
                                (
                                    before[..ver_open].trim().to_string(),
                                    Some(before[ver_open + 1..ver_close].trim().to_string()),
                                )
                            } else {
                                (before.to_string(), None)
                            }
                        } else {
                            (before.to_string(), None)
                        }
                    } else {
                        (before.to_string(), None)
                    };
                    devices.push(DeviceIdentity {
                        udid: udid.to_string(),
                        name,
                        os_version,
                        product_type: None,
                    });
                }
            }
        }
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xctrace_output_and_skips_mac_and_simulators() {
        let sample = "\
== Devices ==
My MacBook Pro (14.4) (11111111-2222-3333-4444-555555555555)
iPhone 8 Farm 1 (16.7.2) (a1b2c3d4e5f600112233445566778899aabbccdd)
iPhone 13 Pro (17.5) (00008110-001A2B3C4D5E6F7A)

== Simulators ==
iPhone 15 (17.5) (AAAA-BBBB-CCCC-DDDD-EEEE)
";
        let found = parse_xctrace_devices(sample);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "iPhone 8 Farm 1");
        assert_eq!(found[0].os_version.as_deref(), Some("16.7.2"));
        assert_eq!(found[1].udid, "00008110-001A2B3C4D5E6F7A");
    }
}
