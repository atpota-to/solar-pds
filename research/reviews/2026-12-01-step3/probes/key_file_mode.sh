#!/bin/sh
# The store that holds the account's secret key is made readable by every
# user, and another user reads the key out of it. Run as root (it uses
# `su nobody`); the directory is made world-traversable as a home directory
# or /srv usually is.
#
#   key_file_mode.sh <solarpds>
set -u
bin=$1
d=$(mktemp -d /tmp/keymode.XXXXXX); chmod 755 "$d"
umask 022
echo "\$ umask; solarpds create-account $d/store.db did:plc:keyleakkeyleakkeyleakkey"
umask
"$bin" create-account "$d/store.db" did:plc:keyleakkeyleakkeyleakkey
ls -l "$d"
echo "\$ su nobody -c 'python3 ... SELECT signing_key FROM account'"
su nobody -s /bin/sh -c "python3 -c \"
import sqlite3, os
db = sqlite3.connect('file:$d/store.db?mode=ro&immutable=1', uri=True)
did, key = db.execute('select did, hex(signing_key) from account').fetchone()
print('uid', os.getuid(), 'read the key of', did + ':', key[:6] + '...' + key[-4:], '(' + str(len(key)//2), 'bytes: curve byte + secret)')
\""
rm -rf "$d"
