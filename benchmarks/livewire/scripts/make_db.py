#!/usr/bin/env python3
"""Writes the SQLite database that both applications read: one `contacts` table of 1,000 rows.

    make_db.py PATH

The rows come from fixed lists and a fixed linear congruential generator, so every run writes the same rows on
every machine. Both applications get a copy of the same file. The script prints the SHA-256 of the rows (not of
the file, whose bytes depend on the SQLite version).
"""

import hashlib
import os
import sqlite3
import sys

FIRST_NAMES = [
    "Aisha", "Ben", "Carmen", "Dmitri", "Elena", "Farid", "Grace", "Hiro", "Ines", "Jonas",
    "Kemal", "Lucia", "Mateo", "Nadia", "Omar", "Priya", "Quentin", "Rosa", "Samir", "Tara",
    "Umar", "Vera", "Wei", "Ximena", "Yusuf", "Zara", "Adele", "Bruno", "Chloe", "Diego",
    "Esme", "Felix", "Gita", "Hugo", "Ivy", "Jamal", "Kira", "Liam", "Maya", "Noah",
]
LAST_NAMES = [
    "Anderson", "Brown", "Carter", "Davidson", "Evans", "Fischer", "Garcia", "Harrison", "Ibrahim", "Jackson",
    "Kowalski", "Larsen", "Morrison", "Nakamura", "Olsen", "Petersen", "Quinn", "Robinson", "Svensson", "Thompson",
    "Usman", "Vargas", "Wilson", "Xu", "Young",
]
COMPANIES = [
    "Acme", "Blue Harbor", "Cedar Labs", "Delta Freight", "Eastwind", "Fjord Systems", "Golden Gate Foods",
    "Helix Bio", "Iron Peak", "Juniper Media", "Kestrel Air", "Lumen Energy", "Maple & Co", "Northstar Bank",
    "Orchid Health", "Pioneer Tools", "Quartz Analytics", "Redwood Retail", "Summit Legal", "Tidewater Travel",
]
ROWS = 1000

SCHEMA = """
create table contacts (
    id integer primary key autoincrement,
    name text not null,
    email text not null,
    company text not null
)
"""


def rows():
    """Every (first, last) pair once, in an order the generator shuffles, with a company each."""
    pairs = [(first, last) for last in LAST_NAMES for first in FIRST_NAMES]
    assert len(pairs) == ROWS
    state = 2026
    for index in range(len(pairs) - 1, 0, -1):  # Fisher-Yates with a fixed LCG (Numerical Recipes' constants).
        state = (state * 1664525 + 1013904223) % 2**32
        other = state % (index + 1)
        pairs[index], pairs[other] = pairs[other], pairs[index]
    for number, (first, last) in enumerate(pairs, start=1):
        state = (state * 1664525 + 1013904223) % 2**32
        company = COMPANIES[state % len(COMPANIES)]
        yield number, f"{first} {last}", f"{first}.{last}{number}@example.com".lower(), company


def digest(connection):
    hasher = hashlib.sha256()
    for row in connection.execute("select id, name, email, company from contacts order by id"):
        hasher.update(("\t".join(str(value) for value in row) + "\n").encode())
    return hasher.hexdigest()


def build(path):
    """Writes the database at path, replacing any there, and returns (row count, SHA-256 of the rows)."""
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    for suffix in ("", "-journal", "-wal", "-shm"):
        if os.path.exists(path + suffix):
            os.remove(path + suffix)

    connection = sqlite3.connect(path)
    connection.execute(SCHEMA)
    connection.executemany("insert into contacts (id, name, email, company) values (?, ?, ?, ?)", rows())
    connection.commit()
    connection.execute("vacuum")
    count = connection.execute("select count(*) from contacts").fetchone()[0]
    found = digest(connection)
    connection.close()
    # Both PHP servers read it, PHP-FPM as this user and FrankenPHP's container as root.
    os.chmod(path, 0o666)
    return count, found


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    count, found = build(sys.argv[1])
    print(f"{sys.argv[1]}: {count} contacts, rows sha256 {found}")


if __name__ == "__main__":
    main()
