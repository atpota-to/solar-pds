//go:build !mattn && !ncruces

package main

import _ "modernc.org/sqlite" // pure Go (C-to-Go translation of SQLite)

const driverName = "sqlite"
