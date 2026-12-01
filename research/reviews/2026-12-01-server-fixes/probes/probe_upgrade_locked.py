"""Open a first-version store with `solarpds accounts` while another
connection holds the write lock for 7 s (as an import does for its whole
run). Run it once with the binary before the fix and once after.

usage: probe_upgrade_locked.py SOLARPDS_BINARY V1_STORE
(the store is copied first; the original is not touched)
"""
import shutil, sqlite3, subprocess, sys, tempfile, threading, time, os

binary, original = sys.argv[1], sys.argv[2]
work = tempfile.mkdtemp(dir=os.path.dirname(os.path.abspath(original)))
store = os.path.join(work, "s.db")
shutil.copy(original, store)
c = sqlite3.connect(store, isolation_level=None, check_same_thread=False)
print("user_version", c.execute("pragma user_version").fetchone()[0])
c.execute("BEGIN IMMEDIATE")
done = threading.Event()


def release():
    time.sleep(7)
    c.execute("COMMIT")
    done.set()


threading.Thread(target=release).start()
t = time.time()
r = subprocess.run([binary, "accounts", store], capture_output=True, text=True)
print("%s accounts, while another connection writes: exit %d after %.1fs" % (os.path.basename(binary), r.returncode, time.time() - t))
print("  stdout:", r.stdout.strip().replace("\n", " | ")[:200])
print("  stderr:", r.stderr.strip()[:200])
done.wait()
shutil.rmtree(work)
