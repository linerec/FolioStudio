//! Read the machine's network configuration without sending discovery traffic.
use super::invalid;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    net::{IpAddr, Ipv4Addr},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(crate) fn output(mut cmd: Command) -> io::Result<String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().ok_or_else(invalid)?;
    let read = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 * 1024 {
            return Err(invalid());
        }
        String::from_utf8(bytes).map_err(|_| invalid())
    });
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait()? {
            let result = read.join().map_err(|_| invalid())?;
            return if status.success() {
                result
            } else {
                Err(io::Error::other("configuration query unsuccessful"))
            };
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(25));
    }
}
pub(crate) fn command(name: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(name);
    cmd.args(args);
    cmd
}
#[cfg(target_os = "windows")]
pub(crate) fn powershell(script: &str) -> Command {
    let script = format!(
        "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); {script}"
    );
    command(
        "powershell",
        &[
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ],
    )
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Network {
    pub addresses: Vec<IpAddr>,
    pub gateway: Option<Ipv4Addr>,
    pub interface: Option<String>,
    pub gateway_source: Option<Ipv4Addr>,
}
/// Includes only addresses relevant to a private IPv4 LAN or a global IPv6 path.
pub fn global_v6(ip: std::net::Ipv6Addr) -> bool {
    let s = ip.segments();
    (s[0] & 0xe000) == 0x2000
        && !(s[0] == 0x2001 && (s[1] == 0xdb8 || s[1] < 0x200))
        && s[0] != 0x2002
        && !(s[0] == 0x3fff && s[1] < 0x1000)
}
pub fn snapshot() -> io::Result<Network> {
    let mut n = platform()?;
    n.addresses.retain(|ip| match ip {
        IpAddr::V4(v) => {
            v.is_private()
                || super::result::public(*ip)
                || (v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
        }
        IpAddr::V6(v) => global_v6(*v),
    });
    n.addresses.sort_unstable();
    n.addresses.dedup();
    Ok(n)
}

#[cfg(target_os = "windows")]
fn platform() -> io::Result<Network> {
    let json = output(powershell(
        r#"
$interfaces=Get-NetIPInterface -AddressFamily IPv4 -ConnectionState Connected
$routes=Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue
$r=$routes | Sort-Object { $idx=$_.InterfaceIndex; $_.RouteMetric + ($interfaces | Where-Object InterfaceIndex -eq $idx | Select-Object -First 1).InterfaceMetric } | Select-Object -First 1
$a=@(Get-NetIPAddress -AddressState Preferred | ForEach-Object { ($_.IPAddress -split '%',2)[0] })
$src=if ($r) { (Find-NetRoute -RemoteIPAddress $r.NextHop -ErrorAction SilentlyContinue | Where-Object IPAddress | Select-Object -First 1).IPAddress }
@{ addresses=$a; gateway=$r.NextHop; interface=$r.InterfaceAlias; gateway_source=$src } | ConvertTo-Json -Compress
"#,
    ))?;
    serde_json::from_str(json.trim()).map_err(io::Error::other)
}
#[cfg(target_os = "linux")]
fn platform() -> io::Result<Network> {
    let mut n = Network::default();
    let text = output(command("ip", &["-o", "addr", "show", "up"]))?;
    for line in text.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        if let Some(ip) = words
            .windows(2)
            .find(|w| w[0] == "inet" || w[0] == "inet6")
            .and_then(|w| w[1].split('/').next()?.parse().ok())
        {
            n.addresses.push(ip);
        }
    }
    if let Ok(text) = output(command("ip", &["-4", "route", "show", "default"])) {
        let mut routes = text
            .lines()
            .map(|line| line.split_whitespace().collect::<Vec<_>>())
            .collect::<Vec<_>>();
        routes.sort_by_key(|words| {
            words
                .windows(2)
                .find(|w| w[0] == "metric")
                .and_then(|w| w[1].parse::<u32>().ok())
                .unwrap_or(0)
        });
        if let Some(route) = routes.first() {
            n.gateway = route
                .windows(2)
                .find(|w| w[0] == "via")
                .and_then(|w| w[1].parse().ok());
            n.interface = route
                .windows(2)
                .find(|w| w[0] == "dev")
                .map(|w| w[1].to_string());
            if let Some(gw) = n.gateway {
                let path = output(command("ip", &["-4", "route", "get", &gw.to_string()]))?;
                let words: Vec<_> = path.split_whitespace().collect();
                n.gateway_source = words
                    .windows(2)
                    .find(|w| w[0] == "src")
                    .and_then(|w| w[1].parse().ok());
            }
        }
    }
    Ok(n)
}
#[cfg(target_os = "macos")]
fn platform() -> io::Result<Network> {
    let mut n = Network::default();
    for line in output(command("ifconfig", &["-a"]))?.lines() {
        let mut w = line.split_whitespace();
        if matches!(w.next(), Some("inet" | "inet6")) {
            if let Some(ip) = w.next().and_then(|s| s.split('%').next()?.parse().ok()) {
                n.addresses.push(ip);
            }
        }
    }
    if let Ok(route) = output(command("route", &["-n", "get", "default"])) {
        for line in route.lines() {
            if let Some(s) = line.trim().strip_prefix("gateway:") {
                n.gateway = s.trim().parse().ok();
            }
            if let Some(s) = line.trim().strip_prefix("interface:") {
                n.interface = Some(s.trim().into());
            }
        }
    }
    if let Some(iface) = &n.interface {
        n.gateway_source = output(command("ipconfig", &["getifaddr", iface]))
            .ok()
            .and_then(|s| s.trim().parse().ok());
    }
    Ok(n)
}
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn platform() -> io::Result<Network> {
    Err(io::ErrorKind::Unsupported.into())
}

impl Network {
    /// Both addresses come from the OS routing table.
    pub fn router_path(&self) -> Option<(IpAddr, IpAddr)> {
        let gw = self.gateway?;
        if gw.is_unspecified() || gw.is_loopback() || gw.is_multicast() {
            return None;
        }
        let local = IpAddr::V4(self.gateway_source?);
        self.addresses
            .contains(&local)
            .then_some((local, gw.into()))
    }
}
