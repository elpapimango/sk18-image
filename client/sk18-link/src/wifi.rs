//! Scan results of the Wi-Fi adapter, as `iw dev wlan0 scan` prints them (see `sk18-wifi-mode scan`).

/// One network the adapter can hear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// The name, as the network announces it.
    pub ssid: String,
    /// Received signal in dBm (stronger is closer to zero).
    pub signal_dbm: i64,
    /// The network asks for a password (WEP, WPA or WPA2/3).
    pub secured: bool,
}

#[derive(Default)]
struct Block {
    ssid: String,
    signal: Option<f64>,
    secured: bool,
}

/// Reads `iw dev <if> scan` output. Networks with the same name are listed once, with their strongest signal;
/// hidden networks (empty name) are left out; the strongest network comes first.
pub fn parse_scan(text: &str) -> Vec<Network> {
    let mut blocks: Vec<Block> = Vec::new();
    for line in text.lines() {
        if line.starts_with("BSS ") {
            blocks.push(Block::default());
            continue;
        }
        let Some(block) = blocks.last_mut() else {
            continue;
        };
        let line = line.trim();
        if let Some(v) = line.strip_prefix("SSID:") {
            block.ssid = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("signal:") {
            block.signal = v.split_whitespace().next().and_then(|s| s.parse().ok());
        } else if line.starts_with("RSN:") || line.starts_with("WPA:") {
            block.secured = true;
        } else if let Some(v) = line.strip_prefix("capability:") {
            if v.contains("Privacy") {
                block.secured = true;
            }
        }
    }

    let mut networks: Vec<Network> = Vec::new();
    for block in blocks {
        if block.ssid.is_empty() {
            continue;
        }
        let network = Network {
            ssid: block.ssid,
            signal_dbm: block.signal.unwrap_or(-100.0).round() as i64,
            secured: block.secured,
        };
        match networks.iter_mut().find(|n| n.ssid == network.ssid) {
            Some(known) if network.signal_dbm > known.signal_dbm => *known = network,
            Some(_) => {}
            None => networks.push(network),
        }
    }
    networks.sort_by(|a, b| b.signal_dbm.cmp(&a.signal_dbm).then_with(|| a.ssid.cmp(&b.ssid)));
    networks
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCAN: &str = "\
BSS aa:bb:cc:00:00:01(on wlan0) -- associated
\tTSF: 1 usec
\tfreq: 2437
\tcapability: ESS Privacy ShortSlotTime (0x0411)
\tsignal: -48.00 dBm
\tSSID: Home
\tRSN:\t * Version: 1
BSS aa:bb:cc:00:00:02(on wlan0)
\tcapability: ESS (0x0001)
\tsignal: -71.00 dBm
\tSSID: Guest
BSS aa:bb:cc:00:00:03(on wlan0)
\tsignal: -30.00 dBm
\tSSID:
BSS aa:bb:cc:00:00:04(on wlan0)
\tcapability: ESS Privacy (0x0011)
\tsignal: -60.00 dBm
\tSSID: Home
\tWPA:\t * Version: 1
BSS aa:bb:cc:00:00:05(on wlan0)
\tcapability: ESS (0x0001)
\tsignal: -55.50 dBm
\tSSID: Open Cafe
";

    #[test]
    fn networks_are_listed_once_strongest_first_and_hidden_ones_are_left_out() {
        let found = parse_scan(SCAN);
        let names: Vec<_> = found.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Open Cafe", "Guest"]);
        assert_eq!(found[0].signal_dbm, -48, "the strongest sighting of Home wins");
        assert!(found[0].secured);
        assert!(!found[1].secured);
        assert_eq!(found[1].signal_dbm, -56, "-55.5 rounds away from zero");
    }

    #[test]
    fn empty_output_gives_no_networks() {
        assert!(parse_scan("").is_empty());
        assert!(parse_scan("command failed: Device or resource busy (-16)\n").is_empty());
    }
}
