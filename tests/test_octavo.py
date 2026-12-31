# -*- coding: utf-8 -*-
"""Octavo's tests: they run the binary, built from rust/ first, on whole projects.

    python3 tests/test_octavo.py                    all of them
    python3 tests/test_octavo.py Lint Audit.test_x  these classes or tests, whichever file they are in

They are in tests/suite/, a file for each subject. One that needs a tool this machine lacks is skipped.
"""
from __future__ import annotations

import importlib
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))


def gathered() -> dict:
    """Every test class of the suite by its name."""
    found = {}
    for file in sorted((HERE / 'suite').glob('[a-z]*.py')):
        part = importlib.import_module(f'suite.{file.stem}')
        for name, x in vars(part).items():
            # what a part takes from another is that other's
            if isinstance(x, type) and issubclass(x, unittest.TestCase) and x.__module__ == part.__name__:
                if name in found:
                    raise SystemExit(f'two test classes are named {name}: one would hide the other')
                found[name] = x
    return found


globals().update(gathered())

if __name__ == '__main__':
    unittest.main(verbosity=2)
