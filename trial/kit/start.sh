#!/usr/bin/env bash
# The one command for the Mac: makes a server, runs the desktop test on it, brings the results over and deletes the server.
# Run it again at any time: it goes on with the server it made and never makes a second one.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
api="${LINODE_API:-https://api.linode.com}"
plan=g6-dedicated-16 label=halter-desktop-test
place="$HOME/.halter-desktop-test" key="$HOME/.ssh/halter-desktop-test"
results="$HOME/Downloads/desktop-test-results.tar.gz"
stop() { printf '\nSTOPPED: %s\n' "$1" >&2; exit 1; }
say() { printf '%s  %s\n' "$(date +%H:%M)" "$1"; }

on_server() { ssh -i "$key" -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$place/known" "root@$ip" "$@"; }
linode() { # method path [body]
  local more=(); [ -z "${3:-}" ] || more=(-d "$3")
  curl -sS -m 60 -X "$1" -H @<(printf 'Authorization: Bearer %s\n' "$token") -H 'content-type: application/json' ${more[@]+"${more[@]}"} "$api/v4/$2"
}

[ -f "$results" ] && [ ! -f "$place/ip" ] && { say "The results are here already: $results. Drop that file in the thread."; exit 0; }
mkdir -p "$place" "$HOME/.ssh" "$HOME/Downloads"; chmod 700 "$place" "$HOME/.ssh"

if [ ! -f "$place/ip" ]; then
  [ -f "$HOME/.halter-keys" ] || stop "there is no file ~/.halter-keys with your DEEPSEEK_API_KEY."
  DEEPSEEK_API_KEY=$(set +u; . "$HOME/.halter-keys" >/dev/null 2>&1; printf %s "${DEEPSEEK_API_KEY:-}")
  [ -n "$DEEPSEEK_API_KEY" ] || stop "DEEPSEEK_API_KEY is not in ~/.halter-keys."
  money=$(curl -sS -m 30 -H @<(printf 'Authorization: Bearer %s\n' "$DEEPSEEK_API_KEY") "${DEEPSEEK_API:-https://api.deepseek.com}/user/balance")
  grep -q '"is_available": *true' <<<"$money" || stop "DeepSeek says the key has no balance or is not valid: $(head -c 200 <<<"$money")"
  balance=$(grep -oE '"total_balance": *"[0-9.]+"' <<<"$money" | head -1 | grep -oE '[0-9.]+')
  say "DeepSeek key works. Balance: $balance"
  [ "${balance%.*}" -ge 10 ] || stop "the test may use up to \$10 of DeepSeek credit. Top up at https://platform.deepseek.com/top_up, then run this again."
  printf 'Paste the Linode token halter-delete and press Enter (it is not shown): '
  read -rs token; echo; token=$(tr -d '[:space:]' <<<"$token")
  servers=$(linode GET linode/instances)
  grep -q '"data"' <<<"$servers" || stop "Linode did not take the token: $(head -c 200 <<<"$servers")"
  if grep -qE "\"label\": *\"$label\"" <<<"$servers"; then stop "a server named $label exists already. Delete it on https://cloud.linode.com/linodes, then run this again."; fi
  [ -f "$key" ] || ssh-keygen -q -t ed25519 -N '' -C halter-desktop-test -f "$key"
  say "Making the server: Dedicated 32 GB, about \$0.43 an hour."
  made=$(linode POST linode/instances "{\"type\":\"$plan\",\"region\":\"us-lax\",\"image\":\"linode/ubuntu24.04\",\"label\":\"$label\",\"booted\":true,\"root_pass\":\"$(openssl rand -hex 24)\",\"authorized_keys\":[\"$(cat "$key.pub")\"]}")
  id=$(grep -oE '"id": *[0-9]+' <<<"$made" | head -1 | grep -oE '[0-9]+') || true
  ip=$(grep -oE '"ipv4": *\[ *"[0-9.]+"' <<<"$made" | head -1 | grep -oE '[0-9]+\.[0-9.]+') || true
  [ -n "$id" ] && [ -n "$ip" ] || stop "Linode did not make the server: $(head -c 400 <<<"$made")"
  # From here on a stop must not leave a server that nothing deletes.
  trap '[ -f "$place/ip" ] || { curl -fsS -m 60 -X DELETE -H @<(printf "Authorization: Bearer %s\n" "$token") "$api/v4/linode/instances/$id" >/dev/null && echo "The server was deleted again." >&2 || echo "DELETE THE SERVER BY HAND: https://cloud.linode.com/linodes/$id" >&2; }' EXIT
  say "Server $id at $ip. Waiting until it answers, one to three minutes."
  for turn in $(seq 60); do on_server true 2>/dev/null && break; [ "$turn" != 60 ] || stop "the server did not answer within 10 minutes."; sleep "${PAUSE:-5}"; done
  # The server gets its own way to end the bill before anything else.
  printf 'header = "Authorization: Bearer %s"\n' "$token" | on_server 'umask 077; cat > /root/delete.conf'
  on_server "systemd-run --quiet --on-active=9h --unit=delete-this-server curl -fsS --retry 10 --retry-all-errors -X DELETE -K /root/delete.conf $api/v4/linode/instances/$id" || stop "the server could not set its own end."
  say "The server deletes itself 9 hours from now, whatever happens."
  COPYFILE_DISABLE=1 tar czf - -C "$here/.." "$(basename "$here")" code-tool | on_server 'mkdir -p /root/test && tar xzf - -C /root/test'
  printf 'DEEPSEEK_API_KEY=%s\n' "$DEEPSEEK_API_KEY" | on_server 'umask 077; cat > /root/model.env'
  on_server "systemd-run --quiet --unit=desktop-test --setenv=HOME=/root bash /root/test/$(basename "$here")/server.sh" || stop "the test did not start."
  echo "$ip" > "$place/ip"
  trap - EXIT
  unset token DEEPSEEK_API_KEY
  say "Started. You can close this window and the lid: the test goes on. Run the same command again to see it and to get the results."
fi

ip=$(cat "$place/ip"); last='' away=0
while true; do
  if now=$(on_server 'cat /root/status.txt' 2>/dev/null); then
    away=0; [ "$now" = "$last" ] || { say "$now"; last=$now; }
    case "$now" in DONE*|ENDED*) break ;; esac
  else
    away=$((away + 1)); [ $away != 10 ] || say "The server has not answered for 10 minutes. Trying on."
    [ $away -lt 60 ] || stop "the server has not answered for an hour. If https://cloud.linode.com/linodes no longer lists $label, it is gone: run rm -r $place"
  fi
  sleep "${PAUSE:-60}"
done
on_server 'cat /root/results.tar.gz' > "$results.part"
[ "$(on_server 'sha256sum < /root/results.tar.gz' | cut -c1-64)" = "$(shasum -a 256 < "$results.part" | cut -c1-64)" ] || stop "the results arrived damaged. Run the same command again."
mv "$results.part" "$results"
on_server 'systemctl start delete-this-server.service' || say "The server could not delete itself now. It tries again at its 9 hours."
rm -rf "$place"
say "The results are in $results, and the server is being deleted."
echo "Drop that file in the thread. That is all."
