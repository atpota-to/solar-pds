// Go net/http + database/sql SQLite driver (selected by build tag, see driver_*.go).
package main

import (
	"database/sql"
	"fmt"
	"log"
	"net/http"
	"os"
)

func env(k, d string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return d
}

func main() {
	db, err := sql.Open(driverName, env("DB", "bench.db"))
	if err != nil {
		log.Fatal(err)
	}
	db.SetMaxOpenConns(1)
	for _, q := range []string{
		"PRAGMA journal_mode=WAL",
		"PRAGMA synchronous=NORMAL",
		"CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v BLOB)",
		"INSERT OR IGNORE INTO kv VALUES ('hello', x'00')",
	} {
		if _, err := db.Exec(q); err != nil {
			log.Fatal(err)
		}
	}
	http.HandleFunc("/health", func(w http.ResponseWriter, r *http.Request) {
		var n int64
		if err := db.QueryRow("SELECT count(*) FROM kv").Scan(&n); err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
		fmt.Fprintf(w, "{\"ok\":true,\"rows\":%d}\n", n)
	})
	log.Fatal(http.ListenAndServe("127.0.0.1:"+env("PORT", "8080"), nil))
}
