"""Copies the public benchmark and adds the two arms to it as drivers of its own. Usage: build-bundle.py <benchmark> <new folder> <arms folder>"""
import shutil
import sys
from pathlib import Path

ENV = '''type = "computer_driver"
module = "driver.py:{name}"
port = 18765

[install.linux]
python = "requirements.txt"
services = [{{ name = "driver", command = "venv/bin/python -m agentenv_protocol.computer.serve driver.py:{name}" }}]
'''
source, target, arms = map(Path, sys.argv[1:])
shutil.copytree(source, target, ignore=shutil.ignore_patterns(".cache", ".git"), symlinks=False)
for folder, name in (("cua-three", "CuaThree"), ("code-tool", "CodeTool")):
    shutil.copytree(arms, target / "envs" / folder, ignore=shutil.ignore_patterns("__pycache__"))
    (target / "envs" / folder / "env.toml").write_text(ENV.format(name=name))
print("ready:", target)
