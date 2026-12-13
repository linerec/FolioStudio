#!/usr/bin/env bash
# For a new, dedicated Ubuntu server. Run from an existing key-authenticated
# session and keep the provider console open until a second SSH login succeeds.
set -euo pipefail

fail() { echo "$*" >&2; exit 1; }
[[ $EUID == 0 && $# == 2 ]] || fail "Usage: sudo bash prepare-server.sh ADMIN SSH_PORT"
admin=$1
port=$2
[[ $admin =~ ^[a-z_][a-z0-9_-]*$ && $admin != root ]] || fail "Expected a non-root admin"
[[ $port =~ ^[1-9][0-9]{0,4}$ && $port -lt 65536 && $port -ne 443 ]] || fail "Invalid SSH port"
source /etc/os-release
[[ $ID == ubuntu ]] || fail "Ubuntu required"
id -nG "$admin" | tr ' ' '\n' | grep -qx sudo || fail "Admin needs sudo access"
account_home=$(getent passwd "$admin" | cut -d: -f6)
keys=$account_home/.ssh/authorized_keys
[[ -s $keys ]] && ssh-keygen -l -f "$keys" >/dev/null || fail "Install and test the admin SSH key first"
sshd -t
sshd -T | grep -Fx "port $port" >/dev/null || fail "Pass the existing SSH port"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ufw unattended-upgrades fail2ban python3-systemd
# Refuse to enable a firewall with existing unrelated allow rules.
for family in user.rules user6.rules; do
    rules=/etc/ufw/$family
    [[ -f $rules ]] || continue
    if awk -v ssh="$port" '/^### tuple ###/ && !(($4=="limit" && $5=="tcp" && $6==ssh) || ($4=="allow" && $5=="tcp" && $6==443)) {bad=1} END {exit !bad}' "$rules"; then
        fail "Review existing UFW rules on this host before running the script"
    fi
done

install -d -m 0755 /etc/ssh/sshd_config.d
policy=/etc/ssh/sshd_config.d/00-folio-relay.conf
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT
if [[ -f $policy ]]; then cp -p -- "$policy" "$stage/old"; fi
cat >"$stage/new" <<'POLICY'
PubkeyAuthentication yes
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin no
POLICY
install -m 0644 "$stage/new" "$policy"
verify_policy() {
    local effective
    effective=$(sshd -T -C "user=$admin,host=localhost,addr=127.0.0.1") || return 1
    for entry in 'pubkeyauthentication yes' 'authenticationmethods publickey' 'passwordauthentication no' 'kbdinteractiveauthentication no' 'permitrootlogin no'; do
        grep -Fx "$entry" <<<"$effective" >/dev/null || return 1
    done
}
if ! sshd -t || ! verify_policy || ! systemctl reload ssh; then
    if [[ -f $stage/old ]]; then cp -p -- "$stage/old" "$policy"; else rm -- "$policy"; fi
    fail "SSH policy validation or reload failed"
fi

ufw default deny incoming
ufw default allow outgoing
ufw limit "$port/tcp"
ufw allow 443/tcp
ufw --force enable
cat >/etc/apt/apt.conf.d/20auto-upgrades <<'APT'
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
APT
install -d -m 0755 /etc/fail2ban/jail.d
cat >/etc/fail2ban/jail.d/folio-relay.local <<JAIL
[sshd]
enabled = true
backend = systemd
port = $port
JAIL
fail2ban-client -t
systemctl enable --now apt-daily.timer apt-daily-upgrade.timer fail2ban
systemctl restart fail2ban
fail2ban-client status sshd
ufw status
echo "Open a second SSH key session and verify sudo before closing the first."
