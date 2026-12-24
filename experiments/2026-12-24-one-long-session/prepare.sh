#!/usr/bin/env bash
# Makes the folder of the run: the project that Halter works in, with the library, its specification
# and the check. Usage: prepare.sh RUN_FOLDER, a folder that doesn't exist yet.
# Needs curl, git, python3 and cargo.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
name=commonmark-0.9.1
sha256=452f9dc859be7f06631ddcb328b6919c67984aca654e5fefb3914d54691aed60

mkdir "$1"
run=$(cd "$1" && pwd)
cd "$run"
curl --fail --silent --show-error --location --output "$name.tar.gz" \
  "https://files.pythonhosted.org/packages/source/c/commonmark/$name.tar.gz"
echo "$sha256  $name.tar.gz" | shasum -a 256 -c -
mkdir unpacked sessions work work/python
tar -xzf "$name.tar.gz" -C unpacked
cp -R "unpacked/$name/commonmark" work/python/commonmark
cp "unpacked/$name/spec.txt" "$here/check.py" work/
rm -r "$name.tar.gz" unpacked
cp "$here/prompt.txt" .
cd work
printf '/rust/target\n__pycache__/\n' > .gitignore
# Kept out of the reach of the session, for counts.py to compare with.
cp -R . ../given
git init --quiet
git add --all
git -c user.name=run -c user.email=run@example.com commit --quiet --message "Start"
{
  uname -srm
  python3 --version
  cargo --version
  halter --version
} | tee "$run/versions.txt"
said=$(python3 check.py 2>&1) || true
if [ "$said" != "There is no rust/Cargo.toml yet." ]; then
  printf 'The check does not run on this machine:\n%s\n' "$said" >&2
  exit 1
fi
echo "Ready. The check runs, and fails as long as there is no port."
