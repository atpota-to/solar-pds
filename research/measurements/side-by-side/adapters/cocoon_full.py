"""Cocoon told to sync every write to the disk before it answers: COCOON_SQLITE_SYNCHRONOUS_FULL=true,
its own switch, which is off by default. All else is as in cocoon.py, loaded once more here.
"""
import common

_cocoon = common.adapter("cocoon")
_settings = _cocoon.settings
_cocoon.settings = lambda *a: _settings(*a) | {"COCOON_SQLITE_SYNCHRONOUS_FULL": "true"}

NAME = "cocoon_full"
TITLE = "Cocoon, told to sync each write"
VERSION, MAX_ACCOUNTS = _cocoon.VERSION, _cocoon.MAX_ACCOUNTS
prepare, start = _cocoon.prepare, _cocoon.start
