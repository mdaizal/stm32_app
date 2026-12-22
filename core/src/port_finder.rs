//! Lists the serial ports and says which of them is the board.

use serde::Serialize;
use serialport::SerialPortType;

const ST_VENDOR: u16 = 0x0483;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortInfo {
    pub name: String,
    pub description: String,
    /// Stays the same when the same USB device comes back under another port name.
    pub id: Option<String>,
    pub is_st_link: bool,
}

/// Available ports: ST-Link first, then other USB ports, then the rest.
pub fn find() -> Vec<PortInfo> {
    let ports = serialport::available_ports().unwrap_or_default();
    arrange(
        ports
            .into_iter()
            .map(|port| match port.port_type {
                SerialPortType::UsbPort(usb) => from_usb(
                    &port.port_name,
                    usb.vid,
                    usb.pid,
                    usb.product.as_deref(),
                    usb.serial_number.as_deref(),
                ),
                _ => PortInfo {
                    name: port.port_name,
                    description: String::new(),
                    id: None,
                    is_st_link: false,
                },
            })
            .collect(),
    )
}

pub fn from_usb(
    name: &str,
    vid: u16,
    pid: u16,
    product: Option<&str>,
    serial: Option<&str>,
) -> PortInfo {
    // ST's debug probes all have product numbers 0x37xx; 0x5740 is ST's virtual COM port example.
    let is_st_link = vid == ST_VENDOR && (pid & 0xFF00) == 0x3700;
    let description = if is_st_link {
        "ST-Link".into()
    } else if vid == ST_VENDOR && pid == 0x5740 {
        "STM32 USB serial".into()
    } else {
        match product {
            Some(product) if !product.trim().is_empty() => product.into(),
            _ => format!("USB {vid:04X}:{pid:04X}"),
        }
    };
    PortInfo {
        name: name.into(),
        description,
        id: Some(format!("{vid:04X}:{pid:04X}:{}", serial.unwrap_or(""))),
        is_st_link,
    }
}

/// The port to connect to without asking: the only ST-Link, or the only port.
pub fn auto_choice(ports: &[PortInfo]) -> Option<&PortInfo> {
    let mut st_links = ports.iter().filter(|p| p.is_st_link);
    match (st_links.next(), st_links.next()) {
        (Some(only), None) => Some(only),
        _ if ports.len() == 1 => ports.first(),
        _ => None,
    }
}

fn arrange(mut ports: Vec<PortInfo>) -> Vec<PortInfo> {
    // macOS lists every device twice; the /dev/cu.* name is the one to open.
    ports.retain(|p| !p.name.starts_with("/dev/tty."));
    ports.sort_by_cached_key(|p| {
        (
            !p.is_st_link,
            p.id.is_none(),
            p.name.len(),
            p.name.to_lowercase(),
        )
    });
    ports.dedup_by(|a, b| a.name == b.name);
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_usb_devices() {
        for (vid, pid, st_link, text) in [
            (0x0483, 0x374B, true, "ST-Link"),
            (0x0483, 0x3754, true, "ST-Link"),
            (0x0483, 0x5740, false, "STM32 USB serial"),
            (0x10C4, 0xEA60, false, "CP2102"),
        ] {
            let p = from_usb("COM5", vid, pid, Some("CP2102"), Some("S1"));
            assert_eq!(p.is_st_link, st_link);
            assert!(p.description.contains(text), "{}", p.description);
            assert_eq!(p.id.unwrap(), format!("{vid:04X}:{pid:04X}:S1"));
        }
        let unnamed = from_usb("COM5", 0x10C4, 0xEA60, Some("  "), None);
        assert_eq!(unnamed.description, "USB 10C4:EA60");
    }

    fn st(name: &str) -> PortInfo {
        from_usb(name, 0x0483, 0x374E, None, Some(name))
    }

    fn plain(name: &str) -> PortInfo {
        PortInfo {
            name: name.into(),
            description: String::new(),
            id: None,
            is_st_link: false,
        }
    }

    #[test]
    fn connects_by_itself_only_when_the_choice_is_clear() {
        let three = [plain("COM1"), st("COM5"), plain("COM9")];
        assert_eq!(auto_choice(&three).map(|p| p.name.as_str()), Some("COM5"));
        assert!(auto_choice(&[st("COM5"), st("COM6")]).is_none());
        let one = [plain("COM1")];
        assert_eq!(auto_choice(&one).map(|p| p.name.as_str()), Some("COM1"));
        assert!(auto_choice(&[plain("COM1"), plain("COM2")]).is_none());
        assert!(auto_choice(&[]).is_none());
    }

    #[test]
    fn st_link_comes_first_then_usb_then_the_rest_in_number_order() {
        let usb = from_usb("COM30", 0x10C4, 0xEA60, None, None);
        let listed = arrange(vec![
            plain("COM10"),
            plain("/dev/tty.usbmodem1"),
            usb,
            plain("COM2"),
            st("COM40"),
            plain("COM2"),
        ]);
        let names: Vec<_> = listed.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["COM40", "COM30", "COM2", "COM10"]);
    }
}
