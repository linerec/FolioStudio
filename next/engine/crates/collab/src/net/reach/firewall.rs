//! Read-only observations are deliberately separate from an explicit elevated
//! action. A matching rule alone cannot prove effective Internet reachability.
use super::system::{command, output};
use serde::{Deserialize, Serialize};
use std::{io, num::NonZeroU16, path::Path, process::Command};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Disabled,
    AllowRule,
    BlockRule,
    Enabled,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Backend {
    Windows,
    MacOs,
    Ufw,
    Firewalld,
    Unknown,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Firewall {
    pub backend: Backend,
    pub state: State,
}
pub fn inspect(port: NonZeroU16) -> Firewall {
    inspect_platform(port).unwrap_or(Firewall {
        backend: Backend::Unknown,
        state: State::Unknown,
    })
}

#[cfg(target_os = "windows")]
fn inspect_platform(port: NonZeroU16) -> io::Result<Firewall> {
    let mut cmd = super::system::powershell(
        r#"
$p=@(Get-NetConnectionProfile | ForEach-Object { if ($_.NetworkCategory -eq 'DomainAuthenticated') {'Domain'} else {$_.NetworkCategory.ToString()} } | Select-Object -Unique)
$profiles=@(Get-NetFirewallProfile -PolicyStore ActiveStore | Where-Object { $p -contains $_.Name })
if ($profiles.Count -eq 0) { 'unknown'; exit }
if ($profiles.Count -gt 0 -and @($profiles | Where-Object Enabled -eq True).Count -eq 0) { 'disabled'; exit }
$filters=@(Get-NetFirewallApplicationFilter -PolicyStore ActiveStore | Where-Object { $_.Program -and [Environment]::ExpandEnvironmentVariables($_.Program) -eq $env:FOLIO_DIAG_PROGRAM })
$actions=@(foreach ($filter in $filters) {
  foreach ($rule in @(Get-NetFirewallRule -AssociatedNetFirewallApplicationFilter $filter | Where-Object { $_.Enabled -eq 'True' -and $_.Direction -eq 'Inbound' })) {
    $applies=$rule.Profile -eq 'Any' -or @($p | Where-Object { ($rule.Profile.ToString() -split ', ') -contains $_ }).Count -gt 0
    if (!$applies) { continue }
    $ports=$rule | Get-NetFirewallPortFilter
    if (($ports.Protocol -in 'Any','TCP','6') -and (('Any' -in $ports.LocalPort) -or ($env:FOLIO_DIAG_PORT -in $ports.LocalPort))) { $rule.Action.ToString() }
  }
})
if ('Block' -in $actions) {'block'} elseif ('Allow' -in $actions) {'allow'} else {'enabled'}
"#,
    );
    cmd.env("FOLIO_DIAG_PROGRAM", std::env::current_exe()?)
        .env("FOLIO_DIAG_PORT", port.to_string());
    let state = match output(cmd)?.trim() {
        "disabled" => State::Disabled,
        "block" => State::BlockRule,
        "allow" => State::AllowRule,
        "enabled" => State::Enabled,
        _ => State::Unknown,
    };
    Ok(Firewall {
        backend: Backend::Windows,
        state,
    })
}
#[cfg(target_os = "macos")]
const MAC_FW: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
#[cfg(target_os = "macos")]
fn inspect_platform(_: NonZeroU16) -> io::Result<Firewall> {
    let global = output(command(MAC_FW, &["--getglobalstate"]))?;
    let state = if global.to_lowercase().contains("disabled") {
        State::Disabled
    } else if output(command(MAC_FW, &["--getblockall"]))?
        .to_lowercase()
        .contains("block all incoming connections is enabled")
    {
        State::BlockRule
    } else {
        let mut get = command(MAC_FW, &["--getappblocked"]);
        get.arg(std::env::current_exe()?);
        let app = output(get).unwrap_or_default().to_lowercase();
        if app.contains("not blocked") || app.contains("permitted") {
            State::AllowRule
        } else if app.contains("is blocked") {
            State::BlockRule
        } else {
            State::Enabled
        }
    };
    Ok(Firewall {
        backend: Backend::MacOs,
        state,
    })
}
#[cfg(target_os = "linux")]
fn inspect_platform(port: NonZeroU16) -> io::Result<Firewall> {
    if output(command("firewall-cmd", &["--state"])).is_ok_and(|s| s.trim() == "running") {
        // firewalld's default zone may differ from the interface's active zone.
        let zone = super::system::snapshot()?
            .interface
            .ok_or(io::ErrorKind::NotFound)?;
        let zone = output(command(
            "firewall-cmd",
            &[&format!("--get-zone-of-interface={zone}")],
        ))?;
        let query = output(command(
            "firewall-cmd",
            &[
                &format!("--zone={}", zone.trim()),
                &format!("--query-port={port}/tcp"),
            ],
        ));
        return Ok(Firewall {
            backend: Backend::Firewalld,
            state: if query.is_ok_and(|s| s.trim() == "yes") {
                State::AllowRule
            } else {
                State::Enabled
            },
        });
    }
    let ufw = match output(command("ufw", &["status"])) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
        Err(_) => {
            return Ok(Firewall {
                backend: Backend::Ufw,
                state: State::Unknown,
            });
        }
    };
    let state = if ufw.lines().any(|l| l == "Status: inactive") {
        State::Disabled
    } else if ufw.lines().any(|l| l == "Status: active") {
        let prefix = format!("{port}/tcp");
        ufw.lines()
            .find_map(|l| {
                let mut words = l.split_whitespace();
                if words.next()? != prefix {
                    return None;
                }
                match words.next()? {
                    "ALLOW" => Some(State::AllowRule),
                    "DENY" | "REJECT" => Some(State::BlockRule),
                    _ => None,
                }
            })
            .unwrap_or(State::Enabled)
    } else {
        State::Unknown
    };
    Ok(Firewall {
        backend: Backend::Ufw,
        state,
    })
}
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn inspect_platform(_: NonZeroU16) -> io::Result<Firewall> {
    Err(io::ErrorKind::Unsupported.into())
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Consent {
    UserConfirmed,
    NotConfirmed,
}

fn ps_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Only the native UI's explicit user action is to call this operation. It has
/// no automatic caller in discovery, monitoring, or deserialization.
pub fn firewall_allow(port: NonZeroU16, consent: Consent) -> io::Result<()> {
    if consent != Consent::UserConfirmed {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let observed = inspect(port);
    if observed.state == State::BlockRule {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if matches!(observed.state, State::AllowRule | State::Disabled) {
        return Ok(());
    }
    let mut cmd = allow_command(observed.backend, port, &std::env::current_exe()?)?;
    if cmd.status()?.success() {
        Ok(())
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn allow_command(backend: Backend, port: NonZeroU16, program: &Path) -> io::Result<Command> {
    let path = program.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let cmd = match backend {
        Backend::Windows => {
            let path = ps_literal(path);
            let rule = format!(
                "$ErrorActionPreference='Stop'; New-NetFirewallRule -Name 'FolioStudio-Collab-{port}' -DisplayName 'Folio Studio Collaboration TCP {port}' -Enabled True -Direction Inbound -Action Allow -Profile Domain,Private -Protocol TCP -LocalPort {port} -Program {path} | Out-Null"
            );
            // The encoded child command preserves spaces and quotes across UAC.
            let script = format!(
                "$ErrorActionPreference='Stop'; $s={}; $p=Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -ArgumentList @('-NoProfile','-NonInteractive','-EncodedCommand',[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($s))) -Wait -PassThru; exit $p.ExitCode",
                ps_literal(&rule)
            );
            command(
                "powershell",
                &["-NoProfile", "-NonInteractive", "-Command", &script],
            )
        }
        Backend::MacOs => {
            let script = "on run argv\nset p to quoted form of (item 1 of argv)\nset fw to \"/usr/libexec/ApplicationFirewall/socketfilterfw\"\ndo shell script (fw & \" --add \" & p & \" && \" & fw & \" --unblockapp \" & p) with administrator privileges\nend run";
            command("osascript", &["-e", script, "--", path])
        }
        Backend::Ufw => command("pkexec", &["ufw", "allow", &format!("{port}/tcp")]),
        Backend::Firewalld => {
            #[cfg(target_os = "linux")]
            {
                let interface = super::system::snapshot()?
                    .interface
                    .ok_or(io::ErrorKind::NotFound)?;
                let zone = output(command(
                    "firewall-cmd",
                    &[&format!("--get-zone-of-interface={interface}")],
                ))?;
                command(
                    "pkexec",
                    &[
                        "firewall-cmd",
                        &format!("--zone={}", zone.trim()),
                        &format!("--add-port={port}/tcp"),
                    ],
                )
            }
            #[cfg(not(target_os = "linux"))]
            {
                return Err(io::ErrorKind::Unsupported.into());
            }
        }
        Backend::Unknown => return Err(io::ErrorKind::Unsupported.into()),
    };
    Ok(cmd)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uac_is_explicit_and_scoped_to_program_tcp_and_private_profile() {
        let p = NonZeroU16::new(49152).unwrap();
        assert_eq!(
            firewall_allow(p, Consent::NotConfirmed).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        let c = allow_command(Backend::Windows, p, Path::new("Folio's Studio.exe")).unwrap();
        let s = c.get_args().last().unwrap().to_string_lossy();
        for part in [
            "-Verb RunAs",
            "-Protocol TCP -LocalPort 49152",
            "-Profile Domain,Private",
            "Folio''''s Studio.exe",
            "-Wait -PassThru",
        ] {
            assert!(s.contains(part), "{part}");
        }
        assert!(!s.contains("Set-NetFirewallProfile"));
    }
}
