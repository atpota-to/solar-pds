//go:build mattn

package main

import _ "github.com/mattn/go-sqlite3" // cgo binding to the C amalgamation

const driverName = "sqlite3"
