"""Makes a store look as 7a68956 made it: version 10 without power.boot."""
import sqlite3
import sys

conn = sqlite3.connect(sys.argv[1])
conn.execute("ALTER TABLE power DROP COLUMN boot")
conn.commit()
print("columns:", [r[1] for r in conn.execute("PRAGMA table_info(power)")])
print("user_version:", conn.execute("PRAGMA user_version").fetchone()[0])
conn.close()
