#!/usr/bin/env bash
set -Eeuo pipefail
cd "$(dirname "$0")"
if [[ $# != 2 || ! $2 =~ ^[a-zA-Z_][a-zA-Z0-9_-]*$ ]]; then
  echo "Usage: sudo bash manage-linux.sh install|upgrade|uninstall DESKTOP_USER" >&2
  exit 2
fi
action=$1
user=$2
unit="novadesk-presence@${user}.service"
binary=/usr/local/libexec/novadesk-service
template=/etc/systemd/system/novadesk-presence@.service
exec 9>/run/novadesk-presence.lock
flock -n 9 || { echo "Another service operation is running" >&2; exit 1; }

active_units() {
  systemctl list-units --state=active,activating --no-legend --plain 'novadesk-presence@*.service' | awk '{print $1}'
}
if [[ $action == uninstall ]]; then
  systemctl disable --now "$unit"
  enabled=$(systemctl list-unit-files --state=enabled --no-legend 'novadesk-presence@*.service')
  active=$(active_units)
  if [[ -z $enabled && -z $active ]]; then
    rm -f "$template" "$binary"
    systemctl daemon-reload
  fi
  exit 0
fi
[[ $action == install || $action == upgrade ]] || exit 2
uid=$(id -u "$user")
[[ $uid != 0 ]] || { echo "Choose a non-root desktop user" >&2; exit 1; }
if [[ $action == upgrade && ( ! -f $template || ! -f $binary ) ]]; then
  echo "Install the service first" >&2
  exit 1
fi
sha256sum --check --strict service.sha256
[[ -d $(dirname "$binary") ]] || install -d -m 0755 "$(dirname "$binary")"
stage=$(mktemp -d "$(dirname "$binary")/.presence.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
install -m 0755 novadesk-service "$stage/novadesk-service"
(cd "$stage" && sha256sum --check --strict -) <service.sha256
install -m 0644 novadesk-presence@.service "$stage/unit"
active=$(active_units)
instances=()
if [[ -n $active ]]; then mapfile -t instances <<<"$active"; fi
enabled=false
if systemctl is-enabled --quiet "$unit"; then enabled=true; fi
if [[ -f $binary ]]; then cp -p "$binary" "$stage/previous"; fi
if [[ -f $template ]]; then cp -p "$template" "$stage/previous-unit"; fi

# Replace files individually on their own filesystem. Keep user overrides intact.
replace_unit() {
  local temp
  temp=$(mktemp "${template}.XXXXXXXX")
  install -m 0644 "$1" "$temp"
  mv -fT "$temp" "$template"
}
rollback() {
  trap - ERR INT TERM
  set +e
  echo "Service update failed, restoring previous files" >&2
  if [[ $action == install && $enabled == false ]]; then systemctl disable --now "$unit"; fi
  if [[ -f $stage/previous ]]; then mv -fT "$stage/previous" "$binary"; else rm -f "$binary"; fi
  if [[ -f $stage/previous-unit ]]; then replace_unit "$stage/previous-unit"; else rm -f "$template"; fi
  systemctl daemon-reload
  for item in "${instances[@]}"; do systemctl restart "$item"; done
  exit 1
}
trap rollback ERR INT TERM
mv -fT "$stage/novadesk-service" "$binary"
replace_unit "$stage/unit"
systemctl daemon-reload
for item in "${instances[@]}"; do systemctl restart "$item"; done
if [[ $action == install ]]; then systemctl enable --now "$unit"; fi
sleep 2
for item in "${instances[@]}"; do systemctl is-active --quiet "$item"; done
if [[ $action == install ]]; then systemctl is-active --quiet "$unit"; fi
trap - ERR INT TERM
