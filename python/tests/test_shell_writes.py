"""Tests for telling a file write, its route and a syntax error from a shell command's text."""

import pytest

from halter_harness.shell_writes import ROUTES, stopped_on_syntax_error, write_route


@pytest.mark.parametrize(
    ("command", "route"),
    [
        ("cat > src/app.py <<'EOF'\nprint('hi')\nEOF", "here_document"),
        ("cat <<EOF > notes.txt\nsome text\nEOF", "here_document"),
        ('cat << "END" | tee config.ini\n[a]\nEND', "here_document"),
        ("cat >> log.txt <<-EOF\n\tline\n\tEOF", "here_document"),
        ("cat <<'EOF' > 'my notes.txt'\nline\nEOF", "here_document"),
        ("# the user's file\ncat > a.sh <<'EOF'\nx\nEOF", "here_document"),
        ("python3 - <<'PY'\nopen('a', 'w').write('x')\nPY\npytest -q > /tmp/log.txt", "script"),
        (
            "python3 - <<'PY'\nfrom pathlib import Path\np = Path('a.py')\n"
            "p.write_text(p.read_text().replace('a', 'b'))\nPY",
            "script",
        ),
        ("python -c \"open('out.txt', 'w').write('x')\"", "script"),
        (
            "cd /app && python3 - <<'PY'\nwith open('b.txt', 'a') as f:\n    f.write('x')\nPY",
            "script",
        ),
        ('perl -e \'open(my $fh, ">", "x.txt"); print $fh 1\'', "script"),
        ("node -e \"require('fs').writeFileSync('a.json', '{}')\"", "script"),
        ("sed -i 's/old/new/' src/main.go", "in_place_edit"),
        ("sed -E -i.bak 's/a/b/g' file.txt", "in_place_edit"),
        ("perl -pi -e 's/a/b/' file.txt", "in_place_edit"),
        ("perl -i.orig -pe 's/a/b/' file.txt", "in_place_edit"),
        ("sed -i '' 's/a/b/' file.txt", "in_place_edit"),
        ("sed --in-place 's/a/b/' x", "in_place_edit"),
        ("patch -p1 < fix.diff", "patch"),
        ("git apply change.patch", "patch"),
        ("cp template.cfg app.cfg", "copy_or_move"),
        ("cd /app && mv old.py new.py", "copy_or_move"),
        ("cp a.py /tmp/a.py.bak && cp -r b c", "copy_or_move"),
        ("grep -n '<<EOF' run.sh\ncp a b", "copy_or_move"),
        ("echo hello > greeting.txt", "redirect"),
        ("echo '<<EOF' > out.txt", "redirect"),
        ("echo $((1 << n)) > out.txt", "redirect"),
        ("make 2>&1 >> build.log", "redirect"),
        ("go vet ./... 2>/tmp/vet.txt", "redirect"),
        ("./run | tee -a out.log", "redirect"),
        ("dd if=/dev/zero of=disk.img bs=1M count=1", "other"),
        ("truncate -s 100 a.txt", "other"),
    ],
)
def test_each_way_of_writing_a_file_has_its_route(command: str, route: str) -> None:
    assert route in ROUTES
    assert write_route(command) == route


@pytest.mark.parametrize(
    "command",
    [
        "ls -la && git status",
        "pytest -q 2>&1 | tail -20",
        "make > /dev/null 2>&1",
        "cat file.txt | tee /dev/stderr",
        "grep -n 'a > b' src/*.py",
        'echo "x >= 1" | bc',
        "python3 - <<'PY'\nprint(open('a.txt').read())\nPY",
        "python3 - <<'PY'\nif a > b:\n    print(a)\nPY",
        'node -e "console.log(a => a + 1)"',
        "git format-patch -1 --stdout",
        "git apply --check fix.patch",
        "patch --dry-run -p1 < fix.diff",
        "git apply --stat fix.patch",
        "perl -Ilib t/run.pl",
        'python3 -c "\nfor d in ds:\n    if d>2: print(d)\n"',
        "cp app.py /tmp/app.py.bak",
        "cp a.py b.py /tmp/backup/",
        "cp --help",
        "mv build.log /dev/null",
        "pip install -e . && npm install",
        "diff <(sort a) <(sort b)",
        "git commit -m \"$(cat <<'EOF'\nAdd it > there\nEOF\n)\"",
    ],
)
def test_a_command_that_writes_no_file_has_no_route(command: str) -> None:
    assert write_route(command) is None


def test_a_here_document_body_is_not_read_as_commands() -> None:
    command = "cat > notes.md <<'EOF'\ncp a b\nsed -i x y\nEOF"
    assert write_route(command) == "here_document"
    body_only = "python3 - <<'EOF'\ncp a b > c\nEOF\necho done"
    assert write_route(body_only) is None


def test_a_body_is_skipped_up_to_its_own_closing_word() -> None:
    assert write_route("python3 - <<'EOF'\nprint(1)\nA = 1\ncp a b\nEOF") is None
    assert write_route("cat <<ONE 3<<TWO\nx\nONE\ny\nTWO\ncp a b") == "copy_or_move"


def test_a_body_closed_by_a_tab_indented_word_ends_there() -> None:
    command = "cat <<-EOF | wc -l\n\tx\n\tEOF\ncp a b"
    assert write_route(command) == "copy_or_move"


@pytest.mark.parametrize(
    "output",
    [
        "exit code 2\nbash: -c: line 3: syntax error near unexpected token `fi'",
        "exit code 2\nbash: -c: line 9: syntax error: unexpected end of file",
        "exit code 2\nbash: -c: line 1: unexpected EOF while looking for matching `\"'",
        "exit code 0\nbash: line 4: warning: here-document at line 1 delimited by end-of-file "
        "(wanted `EOF')",
        "exit code 2\nsh: 1: Syntax error: Unterminated quoted string",
        "exit code 2\nsh: 3: Syntax error: end of file unexpected",
    ],
)
@pytest.mark.parametrize("route", ROUTES)
def test_a_shell_syntax_error_stops_a_write_on_any_route(output: str, route: str) -> None:
    assert stopped_on_syntax_error(output, route)


@pytest.mark.parametrize(
    "output",
    [
        '  File "<stdin>", line 5\n    x = "a\n        ^\nSyntaxError: unterminated string literal',
        "IndentationError: unexpected indent",
        "TabError: inconsistent use of tabs and spaces in indentation",
        "file:///app/a.mjs:2\nSyntaxError: Unexpected token ';'",
    ],
)
def test_an_interpreter_syntax_error_stops_only_a_write_that_is_its_script(output: str) -> None:
    assert stopped_on_syntax_error(output, "script")
    assert not stopped_on_syntax_error(output, "here_document")
    assert not stopped_on_syntax_error(output, "redirect")


@pytest.mark.parametrize(
    "output",
    [
        "exit code 1\nFAILED tests/test_a.py::test_b - AssertionError",
        "exit code 0\nwrote 3 files",
        "SyntaxError: The requested module './a.ts' does not provide an export named 'b'",
        "SyntaxError: Export named 'c' not found in module '/app/d.ts'",
        "test_raises_syntax_error PASSED",
    ],
)
def test_other_failures_are_not_syntax_errors(output: str) -> None:
    assert not stopped_on_syntax_error(output, "script")
