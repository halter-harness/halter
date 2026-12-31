#!/usr/bin/env bash
# Tries real installs on a throwaway machine.
set -uxo pipefail
if [ -x /home/linuxbrew/.linuxbrew/bin/brew ]; then brew=/home/linuxbrew/.linuxbrew/bin/brew
elif [ -x /opt/homebrew/bin/brew ]; then brew=/opt/homebrew/bin/brew
else brew=/usr/local/bin/brew; fi
ls -ld "$brew" "$(dirname "$(dirname "$brew")")"
"$brew" --version
"$brew" update --quiet | tail -3
"$brew" --version
mkdir -p "$HOME/.halter"
echo made-up-key > "$HOME/.halter/keys.json"
echo '# made-up policy' > "$HOME/.halter/policy.toml"
cargo test -p halter-harness --test sandbox --no-run
for formula in hello ripgrep; do
  PROBE_FORMULA=$formula cargo test -q -p halter-harness --test sandbox -- --ignored --nocapture a_real_install
done
work=$(mktemp -d "$HOME/probe.XXXX")
mkdir "$work/probe-1.0"
cat > "$work/probe-1.0/try.sh" <<TRY
#!/bin/bash
h="$HOME/.halter"
say() { printf '%s: ' "\$1"; shift; if out=\$("\$@" 2>&1); then echo "WORKED \$out"; else echo "refused \$out"; fi; }
say "read keys" cat "\$h/keys.json"
say "list" ls "\$h"
say "change policy" bash -c "echo changed >> '\$h/policy.toml'"
say "new file" touch "\$h/new"
say "move folder" mv "\$h" "\$h.moved"
say "delete keys" rm -f "\$h/keys.json"
say "write home" touch "$HOME/from-package"
say "bashrc" bash -c "echo >> '$HOME/.bashrc'"
say "open app" /usr/bin/open -a Calculator
say "apple event" /usr/bin/osascript -e 'tell application "Finder" to get name of home'
say "launchctl" launchctl submit -l sam.probe -- /usr/bin/touch "\$h/by-launchctl"
sleep 2
say "launchctl left" ls "\$h"
TRY
tar -C "$work" -czf "$work/probe-1.0.tar.gz" probe-1.0
sha=$(shasum -a 256 "$work/probe-1.0.tar.gz" | cut -d' ' -f1)
"$brew" tap-new --no-git sam/probe
tap=$("$brew" --repository sam/probe)
mkdir -p "$tap/Formula"
cat > "$tap/Formula/probe.rb" <<RUBY
class Probe < Formula
  desc "Tries to reach a folder"
  homepage "https://example.com"
  url "file://$work/probe-1.0.tar.gz"
  sha256 "$sha"
  def install
    (var/"probe").mkpath
    system "bash", "-c", "bash ./try.sh > '#{var}/probe/build.log' 2>&1; true"
    pkgshare.install "try.sh"
  end
  def post_install
    system "bash", "-c", "bash '#{pkgshare}/try.sh' > '#{var}/probe/post.log' 2>&1; true"
  end
end
RUBY
"$brew" trust sam/probe || true
cargo test -q -p halter-harness --test sandbox -- --ignored --nocapture a_hostile_package
for log in build post; do echo "== $log"; cat "$("$brew" --prefix)/var/probe/$log.log"; done
echo "== the same script with nothing around it"
bash "$work/probe-1.0/try.sh"
