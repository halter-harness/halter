"""Collects the texts to compare on from the libraries' own tests.

Usage: make_inputs.py UNPACKED_FOLDER WORK_FOLDER. Writes WORK_FOLDER/inputs/LIBRARY.json, a list of
[mode, text]. A text that the original fails on is left out, for that mode.
"""

import ast
import json
import re
import sys
from pathlib import Path


def joined(node: ast.expr) -> str | None:
    """The text that a literal stands for, or several joined with +. None for anything else."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        left, right = joined(node.left), joined(node.right)
        if left is not None and right is not None:
            return left + right
    return None


def strings(source: str, calls: set[str] | None = None) -> list[str]:
    """The texts in a Python file, or only the first argument of each call named in `calls`."""
    found = []
    for node in ast.walk(ast.parse(source)):
        if calls is None and isinstance(node, ast.Constant):
            found.append(joined(node))
        elif calls and isinstance(node, ast.Call) and node.args:
            name = getattr(node.func, "id", getattr(node.func, "attr", ""))
            if name in calls:
                found.append(joined(node.args[0]))
    return [text for text in found if text is not None]


def texts(unpacked: Path) -> dict[str, dict[str, list[str]]]:
    """The texts for each library, by the mode they are for, or "" for all of its modes."""

    def read(pattern: str) -> list[str]:
        files = sorted(unpacked.glob(pattern))
        assert files, pattern
        return [file.read_bytes().decode("utf-8", "replace") for file in files]

    def css(*names: str) -> list[str]:
        found = []
        for name in names:
            [text] = read(f"tinycss2-*/tests/css-parsing-tests/{name}.json")
            found += json.loads(text)[::2]
        return found

    a_word = re.compile(r"\b(select|insert|update|create|from|where|begin|case)\b", re.I)
    a_test = re.compile(r"^#data\n(.*?)\n#errors", re.S | re.M)
    [spec] = read("commonmark-*/spec.txt")
    examples = re.findall(r"^`{32} example\n(.*?)^\.\n", spec.replace("\u2192", "\t"), re.S | re.M)
    return {
        "css": {
            "sheet": css("stylesheet", "rule_list", "component_value_list", "one_rule"),
            "block": css("blocks_contents", "declaration_list", "one_declaration"),
            "color": css("color_hexadecimal_3", "color_keywords_3", "color_hsl_3"),
        },
        "sql": {
            "": [
                text
                for source in read("sqlparse-*/tests/test_*.py")
                for text in strings(source)
                if a_word.search(text)
            ]
            + read("sqlparse-*/tests/files/*.sql")
        },
        "js": {
            "": strings(
                read("jsbeautifier-*/jsbeautifier/tests/generated/tests.py")[0],
                {"bt", "test_fragment"},
            )
        },
        "yaml": {
            "": read("pyyaml-*/tests/legacy_tests/data/*.data")
            + read("pyyaml-*/tests/legacy_tests/data/*.canonical")
        },
        "markdown": {"": examples + read("markdown-it-py-*/*.md")},
        "html": {
            "": [
                text
                for tests in read("html5lib-*/html5lib/tests/testdata/tree-construction/*.dat")
                for text in a_test.findall(tests)
            ]
        },
    }


def main(unpacked: Path, work: Path) -> None:
    """Writes the files and says how many texts each has."""
    sys.path.insert(0, str(work))
    from original import LIBRARIES, original

    (work / "inputs").mkdir()
    for library, by_mode in texts(unpacked).items():
        kept = []
        for mode in LIBRARIES[library][1]:
            left_out = 0
            for text in dict.fromkeys(by_mode.get("", []) + by_mode.get(mode, [])):
                try:
                    text.encode()
                    original(library, mode, text).encode()
                except Exception:  # noqa: BLE001 - each library raises errors of its own.
                    left_out += 1
                else:
                    kept.append([mode, text])
            print(f"{library} {mode}: left out {left_out}")
        (work / "inputs" / f"{library}.json").write_text(json.dumps(kept, indent=0))
        print(f"{library}: {len(kept)} texts")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
