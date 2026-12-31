//! Keeps the Wi-Fi adapter in one of two modes and says which one it is in.
//!
//! - **setup**: the access point `sk18-wifi` (open, no password) at `192.168.4.1`, with a DHCP server and every name
//!   resolving to the device, so a phone's sign-in page opens by itself.
//! - **home**: the stored network, joined with `wpa_supplicant` the way the rest of the image runs it.
//!
//! At boot it joins the stored network; without one, or when it cannot join within [`Timing::join`], it is the setup
//! network. Saving a network in the page stores it, leaves the setup network and joins; when that fails, the setup
//! network comes back and the page says why. All changes run on one thread, in order. A scan leaves the setup network
//! up, so the phone stays connected.

use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::ha::SharedHa;
use crate::log::EventLog;
use crate::settings::{parse_status, System, SystemSettings, WifiNetwork, HA_CONF, WLAN, WPA_CONF};
use crate::web::WebApp;
use crate::wifi::{parse_scan, Network};

/// The script that switches the adapter (see `br2-external/.../sk18-wifi-mode`).
pub const WIFI_MODE: &str = "/usr/sbin/sk18-wifi-mode";
/// The setup network's name. It has no password.
pub const SETUP_SSID: &str = "sk18-wifi";
/// The address of the device on the setup network.
pub const SETUP_ADDRESS: &str = "192.168.4.1";
/// The name the device has on the home network (avahi).
pub const MDNS_NAME: &str = "sk18.local";
/// The country used when none is stored yet (the radio rules; the setup page does not ask).
const DEFAULT_COUNTRY: &str = "US";

/// How long things may take.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long a join may take before the setup network comes back.
    pub join: Duration,
    /// How often the link is checked while joining.
    pub poll: Duration,
    /// How long the adapter may take to appear after boot.
    pub adapter: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            join: Duration::from_secs(45),
            poll: Duration::from_secs(2),
            adapter: Duration::from_secs(120),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Starting,
    Setup,
    Joining,
    Home,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Starting => "starting",
            Mode::Setup => "setup",
            Mode::Joining => "joining",
            Mode::Home => "home",
        }
    }
}

#[derive(Debug, Clone)]
struct State {
    mode: Mode,
    ssid: Option<String>,
    ip: Option<String>,
    wpa_state: String,
    last_error: Option<String>,
}

enum Command {
    Scan(mpsc::Sender<Result<Vec<Network>, String>>),
    Join { ssid: String, passphrase: String },
}

/// The Wi-Fi state, shared with the web page. Created by [`start`].
pub struct Wifi {
    state: Mutex<State>,
    events: Arc<EventLog>,
    commands: Mutex<mpsc::Sender<Command>>,
}

impl Wifi {
    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().expect("wifi state lock"));
    }

    fn send(&self, command: Command) -> Result<(), String> {
        self.commands
            .lock()
            .expect("wifi command lock")
            .send(command)
            .map_err(|_| "the Wi-Fi manager has stopped".to_owned())
    }
}

/// Starts the Wi-Fi manager on its own thread and returns the handle the web page uses.
pub fn start<S: System + Clone + Send + 'static>(system: S, events: Arc<EventLog>) -> Arc<Wifi> {
    start_with(system, WPA_CONF, HA_CONF, Timing::default(), events)
}

fn start_with<S: System + Clone + Send + 'static>(
    system: S,
    wpa_conf: impl Into<PathBuf>,
    ha_conf: impl Into<PathBuf>,
    timing: Timing,
    events: Arc<EventLog>,
) -> Arc<Wifi> {
    let (tx, rx) = mpsc::channel();
    let wifi = Arc::new(Wifi {
        state: Mutex::new(State {
            mode: Mode::Starting,
            ssid: None,
            ip: None,
            wpa_state: String::new(),
            last_error: None,
        }),
        events,
        commands: Mutex::new(tx),
    });
    let wpa_conf = wpa_conf.into();
    let worker = Worker {
        settings: SystemSettings::new(system.clone(), wpa_conf.clone(), ha_conf, SharedHa::default()),
        system,
        wpa_conf,
        timing,
        wifi: wifi.clone(),
    };
    thread::spawn(move || worker.run(rx));
    wifi
}

struct Worker<S: System + Clone> {
    system: S,
    settings: SystemSettings<S>,
    wpa_conf: PathBuf,
    timing: Timing,
    wifi: Arc<Wifi>,
}

impl<S: System + Clone> Worker<S> {
    fn run(self, commands: mpsc::Receiver<Command>) {
        self.boot();
        for command in commands {
            self.handle(command);
        }
    }

    fn handle(&self, command: Command) {
        match command {
            Command::Scan(reply) => {
                let _ = reply.send(self.scan());
            }
            Command::Join { ssid, passphrase } => self.join(&ssid, &passphrase),
        }
    }

    fn boot(&self) {
        let stored = std::fs::read_to_string(&self.wpa_conf)
            .ok()
            .and_then(|text| WifiNetwork::parse(&text));
        let Some(network) = stored else {
            self.wifi.events.push("no home network saved: setup network");
            self.go_setup(None);
            return;
        };
        if !self.wait_for_adapter() {
            self.go_setup(Some("no Wi-Fi adapter found".into()));
            return;
        }
        self.go_home(&network.name());
    }

    fn wait_for_adapter(&self) -> bool {
        let start = Instant::now();
        loop {
            if self.system.interface_present(WLAN) {
                return true;
            }
            if start.elapsed() >= self.timing.adapter {
                return false;
            }
            thread::sleep(self.timing.poll);
        }
    }

    /// Starts the setup network. `reason` is what the page shows as the last error.
    fn go_setup(&self, reason: Option<String>) {
        let started = self.system.run(WIFI_MODE, &["ap"], None);
        let up = started.is_ok();
        let error = match (started, reason) {
            (Ok(_), reason) => reason.map(|reason| format!("{reason}; the setup network is back")),
            (Err(e), Some(reason)) => Some(format!("{reason}; the setup network did not start: {e}")),
            (Err(e), None) => Some(format!("the setup network did not start: {e}")),
        };
        if let Some(error) = &error {
            self.wifi.events.push(format!("error: {error}"));
        }
        if up {
            self.wifi
                .events
                .push(format!("setup network {SETUP_SSID} at {SETUP_ADDRESS}"));
        }
        self.wifi.update(|s| {
            s.mode = Mode::Setup;
            s.ssid = None;
            s.ip = None;
            s.wpa_state = if up { "AP" } else { "DOWN" }.into();
            s.last_error = error;
        });
    }

    /// Joins `ssid` with the stored key; falls back to the setup network when that fails.
    fn go_home(&self, ssid: &str) {
        self.wifi.events.push(format!("joining {ssid}"));
        self.wifi.update(|s| {
            s.mode = Mode::Joining;
            s.ssid = Some(ssid.to_owned());
            s.ip = None;
            s.wpa_state = String::new();
        });
        if let Err(e) = self.system.run(WIFI_MODE, &["sta"], None) {
            self.go_setup(Some(format!("could not start the Wi-Fi adapter: {e}")));
            return;
        }
        match self.wait_for_link() {
            Ok(ip) => {
                self.wifi.events.push(format!("joined {ssid} at {ip}"));
                self.wifi.update(|s| {
                    s.mode = Mode::Home;
                    s.ip = Some(ip);
                    s.last_error = None;
                });
            }
            Err(why) => self.go_setup(Some(format!("could not join {ssid}: {why}"))),
        }
    }

    /// The address, once the link is up and has one; after [`Timing::join`], why there is none.
    fn wait_for_link(&self) -> Result<String, String> {
        let start = Instant::now();
        loop {
            let answer = self.system.run("wpa_cli", &["-i", WLAN, "status"], None);
            let status = answer.as_deref().map(parse_status).unwrap_or_default();
            let joined = status.wpa_state == "COMPLETED";
            self.wifi.update(|s| s.wpa_state = status.wpa_state.clone());
            if let (true, Some(ip)) = (joined, status.ip) {
                return Ok(ip);
            }
            if start.elapsed() >= self.timing.join {
                return Err(match answer {
                    Err(e) => format!("the state of the link cannot be read ({e})"),
                    Ok(_) if joined => "connected, but the network gave no address".into(),
                    Ok(_) => "check the password and the signal".into(),
                });
            }
            thread::sleep(self.timing.poll);
        }
    }

    fn join(&self, ssid: &str, passphrase: &str) {
        let country = self
            .settings
            .stored_country()
            .unwrap_or_else(|| DEFAULT_COUNTRY.to_owned());
        match self.settings.store_wifi(ssid, passphrase, &country, false) {
            Ok(()) => self.go_home(ssid),
            Err(e) => {
                self.wifi.events.push(format!("error: {e}"));
                self.wifi.update(|s| s.last_error = Some(e));
            }
        }
    }

    fn scan(&self) -> Result<Vec<Network>, String> {
        self.wifi.events.push("scanning for networks");
        let out = self
            .system
            .run(WIFI_MODE, &["scan"], None)
            .map_err(|e| format!("scan failed: {e}"))?;
        Ok(parse_scan(&out))
    }
}

fn is_hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl WebApp for Wifi {
    fn status(&self) -> Value {
        let s = self.state.lock().expect("wifi state lock").clone();
        json!({
            "device": "SK-18",
            "setup_ssid": SETUP_SSID,
            "setup_address": SETUP_ADDRESS,
            "mdns": MDNS_NAME,
            "events": self.events.snapshot(),
            "wifi": {
                "mode": s.mode.name(),
                "ssid": s.ssid,
                "ip": s.ip,
                "wpa_state": s.wpa_state,
                "last_error": s.last_error,
            },
        })
    }

    fn scan(&self) -> Result<Vec<Network>, String> {
        let (reply, answer) = mpsc::channel();
        self.send(Command::Scan(reply))?;
        answer
            .recv_timeout(Duration::from_secs(60))
            .map_err(|_| "the scan did not finish".to_owned())?
    }

    fn join(&self, ssid: &str, passphrase: &str) -> Result<(), String> {
        if !(8..=63).contains(&passphrase.len()) && !is_hex64(passphrase) {
            return Err("a Wi-Fi password has 8 to 63 characters".into());
        }
        self.send(Command::Join {
            ssid: ssid.to_owned(),
            passphrase: passphrase.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::path::Path;

    /// A system that records what it is asked to run and answers `wpa_cli status` from a script.
    #[derive(Clone, Default)]
    struct Fake {
        calls: Arc<Mutex<Vec<String>>>,
        status: Arc<Mutex<VecDeque<String>>>,
        scan_output: String,
        adapter: bool,
        fail_mode_sta: bool,
        fail_mode_ap: bool,
        no_wpa_cli: bool,
    }

    impl Fake {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn with_status(self, lines: &[&str]) -> Self {
            self.status
                .lock()
                .unwrap()
                .extend(lines.iter().map(|s| s.to_string()));
            self
        }
    }

    impl System for Fake {
        fn run(&self, program: &str, args: &[&str], _stdin: Option<&str>) -> Result<String, String> {
            let call = std::iter::once(program)
                .chain(args.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            self.calls.lock().unwrap().push(call);
            match (program, args) {
                ("wpa_passphrase", _) => Ok(format!("network={{\n\tpsk={}\n}}\n", "ab".repeat(32))),
                (WIFI_MODE, ["sta"]) if self.fail_mode_sta => Err("boom".into()),
                (WIFI_MODE, ["ap"]) if self.fail_mode_ap => Err("hostapd: not found".into()),
                (WIFI_MODE, ["scan"]) => Ok(self.scan_output.clone()),
                (WIFI_MODE, _) => Ok(String::new()),
                ("wpa_cli", _) if self.no_wpa_cli => Err("wpa_cli: not found".into()),
                ("wpa_cli", _) => Ok(self
                    .status
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| "wpa_state=DISCONNECTED\n".into())),
                _ => Err(format!("unexpected {program}")),
            }
        }
        fn spawn_detached(&self, _: &str, _: &[&str]) {}
        fn interface_present(&self, _: &str) -> bool {
            self.adapter
        }
    }

    const NOW: Timing = Timing {
        join: Duration::ZERO,
        poll: Duration::ZERO,
        adapter: Duration::ZERO,
    };

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sk18-supervisor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn worker(fake: &Fake, dir: &Path, timing: Timing) -> (Worker<Fake>, Arc<Wifi>) {
        let events = Arc::new(EventLog::new());
        let wifi = Arc::new(Wifi {
            state: Mutex::new(State {
                mode: Mode::Starting,
                ssid: None,
                ip: None,
                wpa_state: String::new(),
                last_error: None,
            }),
            events,
            commands: Mutex::new(mpsc::channel().0),
        });
        let wpa_conf = dir.join("wpa_supplicant.conf");
        let w = Worker {
            settings: SystemSettings::new(fake.clone(), &wpa_conf, dir.join("ha.json"), SharedHa::default()),
            system: fake.clone(),
            wpa_conf,
            timing,
            wifi: wifi.clone(),
        };
        (w, wifi)
    }

    fn store(dir: &Path, ssid: &str) {
        let net = WifiNetwork {
            ssid: ssid.as_bytes().to_vec(),
            psk: "cd".repeat(32),
            country: "DE".into(),
            hidden: false,
        };
        std::fs::write(dir.join("wpa_supplicant.conf"), net.render()).unwrap();
    }

    #[test]
    fn without_a_stored_network_the_setup_network_is_started() {
        let dir = scratch("no-network");
        let fake = Fake {
            adapter: true,
            ..Fake::default()
        };
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.boot();
        assert_eq!(fake.calls(), [format!("{WIFI_MODE} ap")]);
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.mode, Mode::Setup);
        assert_eq!(s.last_error, None);
    }

    #[test]
    fn a_setup_network_that_does_not_start_is_not_reported_as_up() {
        let dir = scratch("ap-fails");
        let fake = Fake {
            adapter: true,
            fail_mode_ap: true,
            ..Fake::default()
        };
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.boot();
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.wpa_state, "DOWN");
        assert_eq!(
            s.last_error.as_deref(),
            Some("the setup network did not start: hostapd: not found")
        );
        let events = format!("{:?}", wifi.events.snapshot());
        assert!(!events.contains(SETUP_ADDRESS), "{events}");
    }

    #[test]
    fn a_stored_network_that_joins_is_home_with_its_address() {
        let dir = scratch("joins");
        store(&dir, "Home");
        let fake = Fake {
            adapter: true,
            ..Fake::default()
        }
        .with_status(&["wpa_state=COMPLETED\nip_address=192.168.1.20\n"]);
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.boot();
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.mode, Mode::Home);
        assert_eq!(s.ip.as_deref(), Some("192.168.1.20"));
        assert_eq!(s.ssid.as_deref(), Some("Home"));
        assert!(fake.calls().contains(&format!("{WIFI_MODE} sta")));
    }

    #[test]
    fn a_stored_network_that_never_joins_brings_the_setup_network_back_with_the_reason() {
        let dir = scratch("fails");
        store(&dir, "Home");
        let fake = Fake {
            adapter: true,
            ..Fake::default()
        };
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.boot();
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.mode, Mode::Setup);
        assert!(s.last_error.unwrap().starts_with("could not join Home"));
        let calls = fake.calls();
        let sta = calls
            .iter()
            .position(|c| c == &format!("{WIFI_MODE} sta"))
            .unwrap();
        let ap = calls
            .iter()
            .rposition(|c| c == &format!("{WIFI_MODE} ap"))
            .unwrap();
        assert!(sta < ap, "the station is tried first, then the access point");
    }

    #[test]
    fn a_failed_join_says_which_part_failed() {
        for (no_wpa_cli, status, why) in [
            (
                true,
                "",
                "the state of the link cannot be read (wpa_cli: not found)",
            ),
            (
                false,
                "wpa_state=COMPLETED\n",
                "connected, but the network gave no address",
            ),
            (false, "wpa_state=SCANNING\n", "check the password and the signal"),
        ] {
            let dir = scratch("why");
            store(&dir, "Home");
            let fake = Fake {
                adapter: true,
                no_wpa_cli,
                ..Fake::default()
            }
            .with_status(&[status]);
            let (w, wifi) = worker(&fake, &dir, NOW);
            w.boot();
            let error = wifi.state.lock().unwrap().last_error.clone().unwrap();
            assert_eq!(
                error,
                format!("could not join Home: {why}; the setup network is back")
            );
        }
    }

    #[test]
    fn saving_stores_the_network_and_joins_it() {
        let dir = scratch("save");
        let fake = Fake {
            adapter: true,
            ..Fake::default()
        }
        .with_status(&["wpa_state=COMPLETED\nip_address=10.0.0.7\n"]);
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.join("Cafe", "correct horse");
        let stored = std::fs::read_to_string(dir.join("wpa_supplicant.conf")).unwrap();
        assert!(stored.contains(&format!(
            "ssid={}",
            "Cafe".bytes().map(|b| format!("{b:02x}")).collect::<String>()
        )));
        assert!(
            !stored.contains("correct horse"),
            "the passphrase itself is never stored"
        );
        assert!(
            stored.contains("country=US"),
            "no country stored yet: the default is used"
        );
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.mode, Mode::Home);
        assert_eq!(s.ip.as_deref(), Some("10.0.0.7"));
    }

    #[test]
    fn a_failed_station_start_comes_back_to_setup_with_the_reason() {
        let dir = scratch("sta-fails");
        let fake = Fake {
            adapter: true,
            fail_mode_sta: true,
            ..Fake::default()
        };
        let (w, wifi) = worker(&fake, &dir, NOW);
        w.join("Cafe", "correct horse");
        let s = wifi.state.lock().unwrap().clone();
        assert_eq!(s.mode, Mode::Setup);
        assert!(s
            .last_error
            .unwrap()
            .contains("could not start the Wi-Fi adapter"));
    }

    #[test]
    fn a_password_that_is_too_short_is_refused_before_anything_runs() {
        let dir = scratch("short");
        let fake = Fake::default();
        let (w, _) = worker(&fake, &dir, NOW);
        let wifi = w.wifi.clone();
        let (tx, _rx) = mpsc::channel();
        *wifi.commands.lock().unwrap() = tx;
        assert!(wifi.join("Cafe", "short").is_err());
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn a_scan_is_parsed_from_the_script_output() {
        let dir = scratch("scan");
        let fake = Fake {
            scan_output: "BSS aa:bb:cc:00:00:01(on wlan0)\n\tsignal: -40.00 dBm\n\tSSID: Home\n".into(),
            ..Fake::default()
        };
        let (w, _) = worker(&fake, &dir, NOW);
        let found = w.scan().unwrap();
        assert_eq!(found[0].ssid, "Home");
        assert_eq!(found[0].signal_dbm, -40);
    }
}
