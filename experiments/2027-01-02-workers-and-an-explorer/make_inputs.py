"""Collects the texts to compare the ports on from the libraries' own tests.

Usage: make_inputs.py UNPACKED_FOLDER PROJECT_FOLDER HELD_OUT_FOLDER. Writes LIBRARY.json, a list of
[mode, text], in PROJECT_FOLDER/inputs, which the model gets, and in HELD_OUT_FOLDER, which it
doesn't. A text that the original fails on is left out.
"""

import ast
import json
import random
import re
import sys
from pathlib import Path

# One text of this many is held out.
ONE_OF = 5


def strings(source: str) -> list[str]:
    """The texts in a Python file."""
    return [
        node.value
        for node in ast.walk(ast.parse(source))
        if isinstance(node, ast.Constant) and isinstance(node.value, str)
    ]


def texts(unpacked: Path) -> dict[str, dict[str, list[str]]]:
    """The texts for each library, by the mode they are for, or "" for all of its modes."""

    def read(pattern: str) -> list[str]:
        files = sorted(unpacked.glob(pattern))
        assert files, pattern
        return [file.read_bytes().decode("utf-8", "replace") for file in files]

    def css(*names: str) -> list[str]:
        folder = "tinycss2-*/tests/css-parsing-tests"
        return [
            text for name in names for text in json.loads(read(f"{folder}/{name}.json")[0])[::2]
        ]

    a_word = re.compile(r"\b(select|insert|update|create|from|where|begin|case)\b", re.I)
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
        "markdown": {"": examples},
    }


def split(library: str, kept: list[list[str]]) -> tuple[list[list[str]], list[list[str]]]:
    """The pairs of a mode and a text that the model gets, and those that are held out.

    A text is held out in all of its modes, so the model never sees it in another one.
    """
    random.Random(library).shuffle(kept)
    different = list(dict.fromkeys(text for _, text in kept))
    hidden = set(different[: len(different) // ONE_OF])
    return [one for one in kept if one[1] not in hidden], [one for one in kept if one[1] in hidden]


def main(unpacked: Path, project: Path, held_out: Path) -> None:
    """Writes the files and says how many texts each has."""
    sys.path.insert(0, str(project))
    from original import LIBRARIES, original

    (project / "inputs").mkdir()
    held_out.mkdir()
    for library, by_mode in texts(unpacked).items():
        kept = []
        for mode in LIBRARIES[library][1]:
            for text in dict.fromkeys(by_mode.get("", []) + by_mode.get(mode, [])):
                try:
                    text.encode()
                    original(library, mode, text).encode()
                except Exception:  # noqa: BLE001 - each library raises errors of its own.
                    continue
                kept.append([mode, text])
        given, aside = split(library, kept)
        (held_out / f"{library}.json").write_text(json.dumps(aside, indent=0))
        (project / "inputs" / f"{library}.json").write_text(json.dumps(given, indent=0))
        print(f"{library}: {len(given)} texts and {len(aside)} held out")


if __name__ == "__main__":
    main(*(Path(folder).resolve() for folder in sys.argv[1:]))
