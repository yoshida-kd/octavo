# -*- coding: utf-8 -*-
"""`python -m octavo` — the same as the `octavo` command (the Rust octavo hands commands it does not
have yet to this when no other `octavo` is found)."""
import sys

from .cli import main

if __name__ == '__main__':
    sys.exit(main())
