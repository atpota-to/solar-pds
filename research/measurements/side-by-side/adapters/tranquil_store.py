"""Tranquil PDS with its embedded database, tranquil-store: no PostgreSQL and no second process.

All of it is in tranquil.py, which is loaded a second time here with the other store. As in
docs/5_INSTALL_USING_EMBEDDED_DB.md: storage.repo_backend = "tranquil-store" and no database.url.
Its authors call it "not necessarily experimental" and advise PostgreSQL.
"""
import os, sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import common

_tranquil = common.adapter("tranquil")
_tranquil.STORE = "tranquil-store"

NAME = "tranquil_store"
TITLE = "Tranquil PDS + its embedded store"
VERSION = _tranquil.VERSION.partition(", PostgreSQL")[0]
MAX_ACCOUNTS = 0
HELPERS = _tranquil.HELPERS  # stays empty
prepare, start = _tranquil.prepare, _tranquil.start
