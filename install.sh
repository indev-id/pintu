#!/bin/sh
# pintu installer. One program, three uses:
#
#   curl -fsSL https://raw.githubusercontent.com/indev-id/pintu/main/install.sh | sh                       the command line, on your own computer
#   curl -fsSL https://raw.githubusercontent.com/indev-id/pintu/main/install.sh | sudo sh -s -- server     the server, with its web page
#   curl -fsSL https://pintu.example.com/install.sh | sudo sh -s -- agent TOKEN                            the agent, next to your databases
#
# Your own server hands out this script too, and then the program comes from there, in the same version.
# Run it again to upgrade. To remove pintu (your data stays): … | sudo sh -s -- uninstall
#
# Options, as environment variables:
#   PINTU_URL=https://pintu.example.com   server: how people reach it (first install only)
#                                        others: where your server is, when this machine reaches it at another address
#   PINTU_LISTEN=127.0.0.1:3010          server: where it listens (first install only)
#   PINTU_NAME=prod-1                    agent: its name, instead of the name of the machine
#   PINTU_INSECURE=1                     agent: allow a server without https, on a network nobody else can listen on
#   PINTU_VERSION=v0.1.0                 a specific release (default: latest)
#   PINTU_PREFIX=/usr/local              where the program goes
#   PINTU_DOWNLOAD_URL=https://…         download the program from a mirror
set -eu

SERVER=""
REPO="indev-id/pintu"

say() { printf '%s\n' "$*"; }
step() { printf '  \033[32m✓\033[0m %s\n' "$*"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

fetch() {
  if command -v curl >/dev/null 2>&1; then curl -fsSL "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then wget -qO "$2" "$1"
  else die "needs curl or wget"; fi
}

detect() {
  case "$(uname -m)" in
    x86_64|amd64) arch=amd64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) die "there is no pintu for this processor: $(uname -m)" ;;
  esac
  case "$(uname -s)" in
    Linux) os=linux ;;
    Darwin) os=darwin ;;
    *) die "there is no pintu for $(uname -s) here. For Windows, download pintu-windows-amd64.exe from https://github.com/$REPO/releases" ;;
  esac
  PREFIX="${PINTU_PREFIX:-/usr/local}"
  BIN="$PREFIX/bin/pintu"
  SUDO=""
  if [ "$(id -u)" -ne 0 ] && command -v sudo >/dev/null 2>&1; then SUDO=sudo; fi
  systemd=""
  if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then systemd=1; fi
}

put_program() {
  if [ -n "${PINTU_DOWNLOAD_URL:-}" ]; then base="${PINTU_DOWNLOAD_URL%/}"
  elif [ -n "$SERVER" ]; then base="$SERVER/download"
  elif [ -n "${PINTU_VERSION:-}" ]; then base="https://github.com/$REPO/releases/download/$PINTU_VERSION"
  else base="https://github.com/$REPO/releases/latest/download"; fi
  file="pintu-$os-$arch"
  tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
  fetch "$base/$file" "$tmp/pintu" || die "could not download $base/$file"
  fetch "$base/$file.sha256" "$tmp/sum" || die "could not download the checksum $base/$file.sha256"
  expected=$(cut -d' ' -f1 "$tmp/sum")
  if command -v sha256sum >/dev/null 2>&1; then actual=$(sha256sum "$tmp/pintu" | cut -d' ' -f1)
  else actual=$(shasum -a 256 "$tmp/pintu" | cut -d' ' -f1); fi
  [ -n "$expected" ] && [ "$expected" = "$actual" ] || die "the download does not match its checksum"
  step "Downloaded and checked"

  put=$SUDO
  if mkdir -p "$PREFIX/bin" 2>/dev/null && [ -w "$PREFIX/bin" ]; then put=""; fi
  $put mkdir -p "$PREFIX/bin"
  # Try the new one before it replaces one that works.
  $put cp "$tmp/pintu" "$BIN.new"
  $put chmod 755 "$BIN.new"
  new=$("$BIN.new" --version 2>&1) || { $put rm -f "$BIN.new"; die "it does not run on this machine: $new"; }
  $put mv -f "$BIN.new" "$BIN"
  step "Installed $BIN (${new#pintu })"
}

make_user() { # name, home
  id "$1" >/dev/null 2>&1 || $SUDO useradd --system --user-group --home-dir "$2" --no-create-home --shell /usr/sbin/nologin "$1" 2>/dev/null \
    || $SUDO adduser -S -H -h "$2" "$1" 2>/dev/null || die "could not create the user $1"
  $SUDO mkdir -p "$2" /etc/pintu
  $SUDO chown "$1" "$2"
  $SUDO chmod 700 "$2"
}

unit() { # name, description, user, state folder, command, more lines
  $SUDO tee "/etc/systemd/system/$1.service" >/dev/null <<UNIT
[Unit]
Description=$2
Documentation=https://github.com/$REPO
After=network-online.target
Wants=network-online.target

[Service]
User=$3
ExecStart=$BIN $5
Restart=always
RestartSec=2
$6
# It may write to its own folder and nowhere else.
ReadWritePaths=$4
ProtectSystem=strict
ProtectHome=read-only
PrivateTmp=true
PrivateDevices=true
NoNewPrivileges=true
CapabilityBoundingSet=
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectKernelLogs=true
ProtectControlGroups=true
ProtectClock=true
ProtectHostname=true
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=true
RestrictRealtime=true
RestrictSUIDSGID=true
LockPersonality=true
MemoryDenyWriteExecute=true
SystemCallArchitectures=native
UMask=0077

[Install]
WantedBy=multi-user.target
UNIT
  $SUDO systemctl daemon-reload
  $SUDO systemctl enable "$1" >/dev/null 2>&1 || true
  $SUDO systemctl restart "$1"
}

need_root() {
  [ "$(id -u)" -eq 0 ] || [ -n "$SUDO" ] || die "this needs root. Run it with sudo"
}

install_client() {
  SERVER=${PINTU_URL:-$SERVER}
  put_program
  say ""
  say "Now sign in:"
  plain=""
  case "$SERVER" in http://localhost|http://localhost:*|http://127.*) ;; http://*) plain=" --insecure" ;; esac
  printf '\n  \033[1mpintu login %s%s\033[0m\n\n' "${SERVER:-https://pintu.example.com}" "$plain"
  case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) say "$PREFIX/bin is not in your PATH, so add it first."; say "" ;; esac
}

install_server() {
  need_root
  put_program
  if [ -z "$systemd" ]; then
    say ""
    say "There is no systemd here, so start it yourself, or use Docker:"
    say "  $BIN server --data ./pintu-data --url http://localhost:3010"
    say "It prints the link that makes the first admin."
    return
  fi
  make_user pintu /var/lib/pintu
  if [ ! -f /etc/pintu/pintu.env ]; then
    {
      say "# pintu server. After a change: sudo systemctl restart pintu"
      say "PINTU_DATA=/var/lib/pintu"
      say "PINTU_LISTEN=${PINTU_LISTEN:-127.0.0.1:3010}"
      say "# How people and agents reach it"
      if [ -n "${PINTU_URL:-}" ]; then say "PINTU_URL=$PINTU_URL"; else say "#PINTU_URL=https://pintu.example.com"; fi
    } | $SUDO tee /etc/pintu/pintu.env >/dev/null
    $SUDO chmod 600 /etc/pintu/pintu.env
  fi
  unit pintu "pintu server" pintu /var/lib/pintu server "EnvironmentFile=/etc/pintu/pintu.env"
  n=0
  until $SUDO "$BIN" server healthcheck >/dev/null 2>&1; do
    n=$((n + 1)); [ "$n" -lt 40 ] || die "pintu is installed but does not start. See why: sudo journalctl -u pintu"
    sleep 0.5
  done
  step "Running, and starts again after a reboot"
  listen=$($SUDO sed -n 's/^PINTU_LISTEN=//p' /etc/pintu/pintu.env | tail -n 1)
  url=$($SUDO sed -n 's/^PINTU_URL=//p' /etc/pintu/pintu.env | tail -n 1)
  port=${listen##*:}
  say ""
  case "$url" in
    https://*)
      name=${url#https://}
      say "Put https in front, if you have not yet. With Caddy that is all of /etc/caddy/Caddyfile:"
      printf '\n  %s {\n    reverse_proxy 127.0.0.1:%s\n  }\n\n' "${name%%/*}" "$port" ;;
    "")
      if [ -n "${SSH_CONNECTION:-}" ]; then
        say "pintu only listens on this machine until you put https in front. To look at it now, run this on your own computer:"
        printf '\n  ssh -L %s:127.0.0.1:%s %s@%s\n\n' "$port" "$port" "${SUDO_USER:-$(id -un)}" "$(printf '%s' "$SSH_CONNECTION" | cut -d' ' -f3)"
      fi
      say "For your team, set PINTU_URL in /etc/pintu/pintu.env to the https address." ;;
  esac
  if link=$($SUDO "$BIN" server setup-link 2>/dev/null); then
    say "Open this link to become the first admin. Keep it to yourself:"
    printf '\n  \033[1m%s\033[0m\n\n' "$link"
  fi
  say "  Settings  /etc/pintu/pintu.env"
  say "  Data      /var/lib/pintu  (encrypted. Back up pintu.key too, nothing opens without it)"
  say "  Logs      sudo journalctl -u pintu"
  say ""
}

install_agent() {
  need_root
  token=${1:-}
  SERVER=${PINTU_URL:-$SERVER}
  put_program
  conf=/etc/pintu/agent.toml
  if [ "$os" = linux ] && [ -n "$systemd" ]; then make_user pintu-agent /var/lib/pintu-agent; else $SUDO mkdir -p /etc/pintu /var/lib/pintu-agent; fi
  if ! $SUDO grep -q '^id = ' "$conf" 2>/dev/null; then
    [ -n "$SERVER" ] || die "say where your server is, with PINTU_URL=https://pintu.example.com"
    [ -n "$token" ] || die "add the token from the page Agents: … | sudo sh -s -- agent TOKEN"
    set -- agent --config "$conf" --state /var/lib/pintu-agent join "$SERVER"
    if [ -n "${PINTU_NAME:-}" ]; then set -- "$@" --name "$PINTU_NAME"; fi
    if [ -n "${PINTU_INSECURE:-}" ]; then set -- "$@" --insecure; fi
    # Through a pipe, because everyone on this machine can see the arguments of a program.
    printf '%s\n' "$token" | $SUDO "$BIN" "$@" >"$tmp/join" 2>&1 || die "$(tail -n 3 "$tmp/join")"
    step "Connected to $SERVER"
  fi
  if [ -z "$systemd" ]; then
    say ""
    say "There is no systemd here, so keep this running yourself, as root or as a user that can read $conf:"
    say "  $BIN agent run"
  else
    $SUDO chown pintu-agent "$conf"
    # Debian and Ubuntu let this group read the logs in /var/log.
    if getent group adm >/dev/null 2>&1; then $SUDO usermod -aG adm pintu-agent 2>/dev/null || true; fi
    unit pintu-agent "pintu agent" pintu-agent /var/lib/pintu-agent "agent run" "Environment=PINTU_AGENT_CONFIG=$conf PINTU_AGENT_STATE=/var/lib/pintu-agent"
    sleep 1
    $SUDO systemctl is-active --quiet pintu-agent || die "the agent is installed but does not start. See why: sudo journalctl -u pintu-agent"
    step "Running, and starts again after a reboot"
  fi
  say ""
  say "Now tell it what to guard. It asks a few questions:"
  printf '\n  \033[1msudo pintu agent add\033[0m\n\n'
  say "  Settings  $conf"
  say "  Logs      sudo journalctl -u pintu-agent"
  say ""
}

uninstall() {
  need_root
  if [ -n "$systemd" ]; then
    for s in pintu pintu-agent; do
      if [ -f "/etc/systemd/system/$s.service" ]; then
        # The agent removes nothing when it stops, so ask before leaving accounts behind.
        if [ "$s" = pintu-agent ] && $SUDO grep -q '"account"' /var/lib/pintu-agent/accounts.json 2>/dev/null; then
          die "the agent still has temporary accounts in use. End them on the page Access first"
        fi
        $SUDO systemctl disable --now "$s" >/dev/null 2>&1 || true
        $SUDO rm -f "/etc/systemd/system/$s.service"
      fi
    done
    $SUDO systemctl daemon-reload
  fi
  if [ -f /etc/ssh/sshd_config.d/60-pintu.conf ]; then
    $SUDO rm -f /etc/ssh/sshd_config.d/60-pintu.conf /etc/ssh/pintu_authority.pub
    $SUDO systemctl reload ssh 2>/dev/null || $SUDO systemctl reload sshd 2>/dev/null || true
    step "sshd no longer accepts certificates from pintu"
  fi
  $SUDO rm -f "$BIN"
  step "Removed pintu"
  for d in /etc/pintu /var/lib/pintu /var/lib/pintu-agent; do if [ -d "$d" ]; then say "  Still there: $d"; fi; done
}

# Everything runs from here, so a download that is cut short does nothing.
main() {
  detect
  what=${1:-client}
  [ $# -eq 0 ] || shift
  case "$what" in
    client) install_client ;;
    server) install_server ;;
    agent) install_agent "$@" ;;
    uninstall) uninstall ;;
    *) die "unknown: $what. Use client, server, agent or uninstall" ;;
  esac
}
main "$@"
