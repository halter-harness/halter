#!/usr/bin/env bash
# Makes the folder of the run: the project that Halter works in, with the six libraries, the texts to
# compare on and the check. Usage: prepare.sh RUN_FOLDER, a folder that doesn't exist yet.
# Needs curl, git, python3 from 3.10 on, cargo, and halter on the PATH.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# Apple's own python3 can be 3.9, which check.py is too new for.
python3 -c 'import sys; sys.exit(sys.version_info < (3, 10) and "This needs Python 3.10 or later.")'
files=https://files.pythonhosted.org/packages/source

mkdir "$1"
run=$(cd "$1" && pwd)
cd "$run"
mkdir archives unpacked sessions work work/python
while read -r sha256 path; do
  name=$(basename "$path")
  curl --fail --silent --show-error --location --output "archives/$name" "$files/$path"
  echo "$sha256  archives/$name" | shasum -a 256 -c -
  tar -xzf "archives/$name" -C unpacked
done << 'ARCHIVES'
452f9dc859be7f06631ddcb328b6919c67984aca654e5fefb3914d54691aed60 c/commonmark/commonmark-0.9.1.tar.gz
10c0972f6fc0fbee87c3edb76549357415e94548c1ae10ebccdea16fb404a9b7 t/tinycss2/tinycss2-1.4.0.tar.gz
b36a1c245f2d304965eb4e0a82848379241dc04b865afcc4aab16748587e1923 w/webencodings/webencodings-0.5.1.tar.gz
09f67787f56a0b16ecdbde1bfc7f5d9c3371ca683cfeaa8e6ff60b4807ec9272 s/sqlparse/sqlparse-0.5.3.tar.gz
5bb18d9efb9331d825735fbc5360ee8f1aac5e52780042803943aa7f854f7592 j/jsbeautifier/jsbeautifier-1.15.4.tar.gz
ff70335d468e7eb6ec65b95b99d3a2836546063f63acc5171de367e834932a81 s/six/six-1.17.0.tar.gz
d584d9ec91ad65861cc08d42e834324ef890a082e591037abe114850ff7bbc3e p/pyyaml/pyyaml-6.0.2.tar.gz
e3f60a94fa066dc52ec76661e37c851cb232d92f9886b15cb560aaada2df8feb m/markdown-it-py/markdown-it-py-3.0.0.tar.gz
bb413d29f5eea38f31dd4754dd7377d4465116fb207585f97bf925588687c1ba m/mdurl/mdurl-0.1.2.tar.gz
b2e5b40261e20f354d198eae92afc10d750afb487ed5e50f9c4eaf07c184146f h/html5lib/html5lib-1.1.tar.gz
ARCHIVES
cp -R unpacked/tinycss2-*/tinycss2 unpacked/webencodings-*/webencodings \
  unpacked/sqlparse-*/sqlparse unpacked/jsbeautifier-*/jsbeautifier unpacked/six-*/six.py \
  unpacked/pyyaml-*/lib/yaml unpacked/markdown-it-py-*/markdown_it unpacked/mdurl-*/src/mdurl \
  unpacked/html5lib-*/html5lib work/python/
# The libraries' own tests stay out: inputs/ holds their texts, and what they want is the original's.
rm -r work/python/html5lib/tests work/python/jsbeautifier/tests \
  work/python/jsbeautifier/unpackers/tests
cp "$here/original.py" "$here/check.py" work/
python3 "$here/make_inputs.py" unpacked work
rm -r archives unpacked
find work -name __pycache__ -prune -exec rm -r {} +
cp "$here/prompt.txt" .
# The run has a Halter home of its own, and Halter hides only the home in use from the model.
mkdir home
printf '[files]\nhidden = ["~/.halter"]\n' > home/policy.toml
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
