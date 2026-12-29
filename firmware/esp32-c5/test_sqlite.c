// Tests SQLite on the card's file system (`main/files.c`, `main/volume.c`, `main/mend.c`) on a
// computer, with the card of `test_files.c`, which is a part of this.
//
//     test_sqlite IMAGE FIRST HOW_MANY
//
// `test_files.c` knows what each file should have, and not what SQLite makes of it: which bytes
// it goes by before they are synced, and what it does with an error. So here a database has
// posts put into it, changed and deleted, by chance, with SQLite built and set as for the chip.
// Commands to the card fail, for a while it takes no writes, and the power goes. Whoever was
// told that a post is written has to find it, now and after the next start, and SQLite's own
// check has to find nothing wrong. Here the card can also be unable to read any sector that it
// was writing when the power went.
//
// `trials.py files` builds and runs it.

#define main files_main
#include "test_files.c"
#undef main

#include <sqlite3.h>

#define POSTS 300
#define STARTS 12
#define ACTS 200
#define SHUT 8  // how a start ends if the store cannot be opened, and `mend.c` leaves it so
#define SEVEN 7 // posts of the part with a log that cannot be read somewhere
#define FD 1000 // what SQLite and `mend.c` see of a file on the card is this much more

// The way to the card. SQLite asks through a table of system calls, but for `fsync`, and
// `mend.c` is built to call these.

int card_open(const char *path, int flags, ...)
{
    int fd = fs->open_p(0, path, flags & (O_ACCMODE | O_CREAT | O_EXCL | O_TRUNC), 0600);
    return fd < 0 ? fd : fd + FD;
}

int card_close(int fd) { return fs->close_p(0, fd - FD); }
int card_access(const char *path, int how) { return fs->dir->access_p(0, path, how); }
int card_stat(const char *path, struct stat *st) { return fs->dir->stat_p(0, path, st); }
int card_fstat(int fd, struct stat *st) { return fs->fstat_p(0, fd - FD, st); }
int card_unlink(const char *path) { return fs->dir->unlink_p(0, path); }
int card_truncate(int fd, off_t to) { return fs->dir->ftruncate_p(0, fd - FD, to); }
ssize_t card_read(int fd, void *to, size_t n) { return fs->read_p(0, fd - FD, to, n); }

ssize_t card_write(int fd, const void *from, size_t n)
{
    return fs->write_p(0, fd - FD, from, n);
}

ssize_t card_pread(int fd, void *to, size_t n, off_t at)
{
    return fs->pread_p(0, fd - FD, to, n, at);
}

ssize_t card_pwrite(int fd, const void *from, size_t n, off_t at)
{
    return fs->pwrite_p(0, fd - FD, from, n, at);
}

int card_fcntl(int fd, int what, ...)
{
    va_list more;
    va_start(more, what);
    struct flock *lock = va_arg(more, struct flock *);
    va_end(more);
    if (what == F_GETLK) {
        lock->l_type = F_UNLCK;
    }
    return 0;
}

int card_wait(useconds_t us) { return 0; }
int card_mode(int fd, mode_t mode) { return 0; }
int card_owner(int fd, uid_t user, gid_t group) { return 0; }

int card_folder(const char *path, int *fd)
{
    *fd = -1;
    return SQLITE_CANTOPEN;
}

int fsync(int fd) { return fd < FD ? 0 : fs->fsync_p(0, fd - FD); }
int fdatasync(int fd) { return fsync(fd); }

static void use_the_card(void)
{
    static const struct { const char *name; void *does; } calls[] = {
        {"open", card_open}, {"close", card_close}, {"access", card_access},
        {"stat", card_stat}, {"lstat", card_stat}, {"fstat", card_fstat},
        {"ftruncate", card_truncate}, {"fcntl", card_fcntl}, {"read", card_read},
        {"write", card_write}, {"pread", card_pread}, {"pwrite", card_pwrite},
        {"unlink", card_unlink}, {"fchmod", card_mode}, {"fchown", card_owner},
        {"openDirectory", card_folder},
    };
    sqlite3_vfs *vfs = sqlite3_vfs_find("unix-excl");
    for (size_t n = 0; n < sizeof calls / sizeof *calls; n++) {
        if (vfs->xSetSystemCall(vfs, calls[n].name, (sqlite3_syscall_ptr)calls[n].does)) {
            wrong("SQLite has no %s", calls[n].name);
        }
    }
}

// What there should be, which outlives the starts: a version of each post, or 0 for none. Of a
// write that was refused nobody knows, until the next that is not.
static struct posts {
    int now[POSTS], maybe[POSTS];
    int last;
    int told, refused, mended, shut;
} *posts;

static void text_of(int post, int version, char *out)
{
    unsigned length = version ? 20 + (post * 7919u + version * 104729u) % 1500 : 0;
    for (unsigned n = 0; n < length; n++) {
        out[n] = 'a' + (post + version * 13u + n * (1 + version % 5)) % 26;
    }
    out[length] = 0;
}

static int ask(sqlite3 *db, const char *what)
{
    return sqlite3_exec(db, what, NULL, NULL, NULL);
}

static sqlite3 *open_posts(void)
{
    sqlite3 *db;
    if (sqlite3_open_v2("/pds.db", &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, "unix-excl")
        || ask(db, "PRAGMA journal_mode=WAL") || ask(db, "PRAGMA synchronous=FULL")
        || ask(db, "PRAGMA cache_size=20")
        || ask(db, "CREATE TABLE IF NOT EXISTS"
                   " post(id INTEGER PRIMARY KEY, version INT, text TEXT)")) {
        doing("open the database: %s", sqlite3_errmsg(db));
        sqlite3_close(db);
        return NULL;
    }
    return db;
}

// The log can end in the middle of a sector after a cut, and what is written next would share
// that with the last post. So it is emptied before anything is written, and until then whoever
// else would write to it is refused: see `empty_log` in `app/src/serve.rs`.
static void empty_log(sqlite3 *db, sqlite3 *other)
{
    sqlite3_stmt *empties;
    doing("sign in before the log is emptied");
    solarpds_files_log_for(ONLY_ME);
    task++;
    if (ask(other, "INSERT INTO post VALUES(1000, 1, 'too early')") != SQLITE_IOERR) {
        wrong("the log is written to: %s", sqlite3_errmsg(other));
    }
    task--;
    doing("empty the log at the start");
    if (sqlite3_prepare_v2(db, "PRAGMA wal_checkpoint(TRUNCATE)", -1, &empties, NULL)
        || sqlite3_step(empties) != SQLITE_ROW || sqlite3_column_int(empties, 0) != 0
        || sqlite3_finalize(empties)) {
        wrong("the log cannot be emptied: %s", sqlite3_errmsg(db));
    }
    solarpds_files_log_for(EVERYBODY);
}

// Reads every post. After a start those that nobody knew of are known by what is there.
static void read_posts(sqlite3 *db, bool started)
{
    sqlite3_stmt *all;
    int found[POSTS] = {0};
    char text[1600];
    if (sqlite3_prepare_v2(db, "SELECT id, version, text FROM post", -1, &all, NULL)) {
        wrong("the posts cannot be read: %s", sqlite3_errmsg(db));
    }
    while (sqlite3_step(all) == SQLITE_ROW) {
        int post = sqlite3_column_int(all, 0);
        found[post] = sqlite3_column_int(all, 1);
        text_of(post, found[post], text);
        if (strcmp(text, (const char *)sqlite3_column_text(all, 2)) != 0) {
            wrong("post %d has another text", post);
        }
    }
    if (sqlite3_finalize(all)) {
        wrong("the posts cannot be read to their end: %s", sqlite3_errmsg(db));
    }
    for (int post = 0; post < POSTS; post++) {
        if (found[post] != posts->now[post]
            && !(started && posts->maybe[post] != NONE && found[post] == posts->maybe[post])) {
            wrong("post %d has version %d, and %d was told to be written", post, found[post],
                  posts->now[post]);
        }
        if (started) {
            posts->now[post] = found[post];
            posts->maybe[post] = NONE;
        }
    }
}

static void check(sqlite3 *db)
{
    sqlite3_stmt *says;
    if (sqlite3_prepare_v2(db, "PRAGMA integrity_check", -1, &says, NULL)
        || sqlite3_step(says) != SQLITE_ROW
        || strcmp((const char *)sqlite3_column_text(says, 0), "ok") != 0) {
        wrong("SQLite finds: %s", sqlite3_errmsg(db));
    }
    sqlite3_finalize(says);
}

// Puts a post there or deletes it, and notes what was said of it.
static void post_one(sqlite3 *db)
{
    int post = rand() % POSTS, version = by_chance(8) ? 0 : posts->last + 1;
    char text[1600], what[1700];
    if (posts->maybe[post] != NONE) {
        return;
    }
    text_of(post, version, text);
    if (version) {
        snprintf(what, sizeof what, "INSERT OR REPLACE INTO post VALUES(%d, %d, '%s')", post,
                 version, text);
    } else {
        snprintf(what, sizeof what, "DELETE FROM post WHERE id = %d", post);
    }
    doing("%.40s", what);
    posts->maybe[post] = version;
    posts->last += version != 0;
    if (ask(db, what)) {
        posts->refused++;
    } else if (sqlite3_changes(db)) {
        posts->told++;
        posts->now[post] = version;
        memset(posts->maybe, 0xff, sizeof posts->maybe); // what was refused is written over
    } else {
        posts->maybe[post] = NONE;
    }
}

// A file is written and gets its name, as an image does.
static void image_one(void)
{
    static uint8_t image[70000];
    static unsigned made;
    char path[40];
    doing("an image");
    snprintf(path, sizeof path, "/images/part-%u", made++);
    int fd = fs->open_p(0, path, O_RDWR | O_CREAT | O_TRUNC, 0);
    if (fd >= 0) {
        fs->pwrite_p(0, fd, image, rand() % sizeof image, 0);
        fs->fsync_p(0, fd);
        fs->close_p(0, fd);
        fs->dir->rename_p(0, path, "/images/one");
    }
}

// A start. All has to be as it was told to be.
static sqlite3 *start_with_posts(bool last, sqlite3 **other)
{
    srand(number);
    doing("start");
    start();
    if (!all_lead_to_an_end()) {
        _exit(1);
    }
    use_the_card();
    fs->dir->mkdir_p(0, "/images", 0700);
    sqlite3 *db = open_posts();
    if (!db && !solarpds_mend("/pds.db")) {
        // It cannot tell a cut from damage if the log had been begun again, which has what was
        // there before in it, or if a write had been refused before.
        posts->shut++;
        _exit(*dead ? SHUT : 1);
    } else if (!db) {
        posts->mended++;
        db = open_posts();
    }
    if (!db || !(*other = open_posts())) {
        wrong("it cannot be opened");
    }
    // The power can go at once.
    if (!last && !by_chance(3)) {
        left = rand() % 3;
        cut_after = rand() % (by_chance(4) ? 100 : 9000);
    }
    empty_log(db, *other);
    doing("look after the start");
    pause_faults(true);
    read_posts(db, true);
    check(db);
    pause_faults(false);
    return db;
}

// After the last cut somebody has to look as well.
static void start_and_look(void)
{
    sqlite3 *other;
    start_with_posts(true, &other);
}

// Work goes on until it is done or the power goes.
static void post_for_a_while(void)
{
    char every[60];
    sqlite3 *other, *db = start_with_posts(false, &other);
    snprintf(every, sizeof every, "PRAGMA wal_autocheckpoint=%d", 20 + rand() % 200);
    ask(db, every);
    static const double often[] = {0, 0.002, 0.01, 0.03};
    fails = often[rand() % 4];
    int refuses_at = by_chance(3) ? rand() % ACTS : ACTS, again_at = refuses_at + rand() % 40;
    for (int done = 0; done < ACTS; done++) {
        refuses = done >= refuses_at && done < again_at;
        int what = rand() % 20;
        if (what == 0) {
            doing("empty the log");
            ask(db, by_chance(2) ? "PRAGMA wal_checkpoint(TRUNCATE)" : "PRAGMA wal_checkpoint");
        } else if (what == 1) {
            image_one();
        } else if (what == 2) {
            doing("read%s", refuses ? " while the card takes no writes" : "");
            pause_faults(true);
            read_posts(by_chance(2) ? db : other, false);
            pause_faults(false);
        } else {
            post_one(db);
        }
    }
}

// Seven posts, which stay in the log.
static void post_seven(void)
{
    char what[1700], text[1600];
    start();
    use_the_card();
    sqlite3 *db = open_posts();
    ask(db, "PRAGMA wal_autocheckpoint=0");
    for (int post = 0; post < SEVEN; post++) {
        text_of(post, 1, text);
        snprintf(what, sizeof what, "INSERT INTO post VALUES(%d, 1, '%s')", post, text);
        if (ask(db, what)) {
            wrong("post %d: %s", post, sqlite3_errmsg(db));
        }
    }
}

// How many posts there are if a sector of the card cannot be read, and SHUT if the store is
// left shut.
static void count_posts(void)
{
    sqlite3_stmt *all;
    int found = 0;
    start();
    use_the_card();
    sqlite3 *db = open_posts();
    if (!db && solarpds_mend("/pds.db")) {
        db = open_posts();
    }
    if (!db || sqlite3_prepare_v2(db, "SELECT id FROM post", -1, &all, NULL)) {
        _exit(SHUT);
    }
    while (sqlite3_step(all) == SQLITE_ROW) {
        found++;
    }
    _exit(sqlite3_finalize(all) ? SHUT : 100 + found);
}

// A card loses any one sector in the middle of posts that were answered, and not in a cut. Then
// `mend.c` must not take it for the end. Of the last post it cannot know. Returns how often it did.
static int lose_each(size_t size)
{
    int bad = 0, shut = 0;
    uint8_t *before = malloc(size);
    number = 0;
    if (in_a_child(post_seven)) {
        return 1;
    }
    memcpy(before, disk, size);
    for (uint32_t sector = (disk[14] | disk[15] << 8) + 1; sector < sectors; sector++) {
        // Those of the log and the database are among the few that are not empty.
        const uint8_t *at = before + (size_t)sector * SECTOR;
        if (at[0] == 0 && memcmp(at, at + 1, SECTOR - 1) == 0) {
            continue;
        }
        memcpy(disk, before, size);
        *dead = sector;
        int ended = in_a_child(count_posts);
        shut += ended == SHUT;
        if (ended >= 100 && ended < 100 + SEVEN - 1) {
            printf("card 0: without sector %u of the card only %d posts are there\n", sector,
                   ended - 100);
            bad++;
        }
    }
    *dead = 0;
    free(before);
    if (shut < 20) {
        printf("card 0: only %d sectors of the store keep it shut\n", shut);
        bad++;
    }
    return bad;
}

// Takes all the room on the card but this much.
static void fill_all_but(int bytes)
{
    int fd = fs->open_p(0, "/rest", O_RDWR | O_CREAT, 0), size = 0;
    for (int step = 1 << 20; step >= 1 << 15; step /= 2) {
        while (fs->dir->ftruncate_p(0, fd, size + step) == 0) {
            size += step;
        }
        fs->dir->ftruncate_p(0, fd, size);
    }
    if (size < bytes || fs->dir->ftruncate_p(0, fd, size - bytes) || fs->close_p(0, fd)) {
        wrong("the card cannot be filled");
    }
}

// A store that came from a computer is no longer than it has to be. If the card has less free
// than the megabyte by which such a file grows, its log can be emptied all the same.
static void empty_on_a_full_card(void)
{
    static uint8_t page[4096];
    start();
    use_the_card();
    doing("empty the log on a full card");
    sqlite3 *db = open_posts(), *other;
    for (int post = 0; post < 100; post++) {
        post_one(db);
    }
    sqlite3_stmt *pages;
    sqlite3_prepare_v2(db, "PRAGMA page_count", -1, &pages, NULL);
    int count = sqlite3_step(pages) == SQLITE_ROW ? sqlite3_column_int(pages, 0) : 0;
    sqlite3_finalize(pages);
    sqlite3_close(db);
    int from = fs->open_p(0, "/pds.db", O_RDONLY, 0), to = fs->open_p(0, "/copy", O_RDWR | O_CREAT, 0);
    for (int n = 0; n < count; n++) {
        fs->pread_p(0, from, page, sizeof page, n * (int)sizeof page);
        fs->pwrite_p(0, to, page, sizeof page, n * (int)sizeof page);
    }
    fs->fsync_p(0, to);
    fs->close_p(0, from);
    fs->close_p(0, to);
    if (count < 10 || fs->dir->rename_p(0, "/copy", "/pds.db")) {
        wrong("there is no store of %d pages", count);
    }
    db = open_posts();
    other = open_posts();
    ask(db, "PRAGMA wal_autocheckpoint=0");
    bool grows = by_chance(2);
    for (int post = 0; post < (grows ? 60 : 2); post++) {
        post_one(db);
    }
    fill_all_but(500000);
    empty_log(db, other);
    read_posts(db, false);
    check(db);
}

int main(int count, char **given)
{
    int image = count == 4 ? open(given[1], O_RDWR) : -1;
    if (image < 0) {
        fprintf(stderr, "test_sqlite IMAGE FIRST HOW_MANY\n");
        return 2;
    }
    size_t size = lseek(image, 0, SEEK_END);
    int shared = MAP_SHARED | MAP_ANONYMOUS;
    disk = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, image, 0);
    model = mmap(NULL, sizeof *model, PROT_READ | PROT_WRITE, shared, -1, 0);
    posts = mmap(NULL, sizeof *posts, PROT_READ | PROT_WRITE, shared, -1, 0);
    uint8_t *empty = malloc(size);
    if (disk == MAP_FAILED || model == MAP_FAILED || posts == MAP_FAILED || !empty) {
        perror("test_sqlite");
        return 2;
    }
    sectors = first_file = size / SECTOR; // so that any can be spoilt
    dead = &model->dead;
    memcpy(empty, disk, size);
    int cuts = 0, bad = lose_each(size), first = atoi(given[2]), cards = atoi(given[3]);
    for (int card = first; card < first + cards; card++) {
        memcpy(disk, empty, size);
        memset(posts->now, 0, sizeof posts->now);
        posts->last = 0;
        memset(posts->maybe, 0xff, sizeof posts->maybe);
        model->dead = 0;
        number = card * TURNS;
        srand(number);
        if (card % 10 == 0) {
            bad += in_a_child(empty_on_a_full_card) != 0;
            continue;
        }
        for (int turn = 0; turn <= STARTS; turn++) {
            number = card * TURNS + turn;
            int ended = in_a_child(turn < STARTS ? post_for_a_while : start_and_look);
            cuts += ended == CUT;
            if (ended != 0 && ended != CUT) {
                bad += ended != SHUT;
                break;
            }
        }
    }
    printf("%d posts were written, and %d refused\n", posts->told, posts->refused);
    printf("%d stores were opened again though a sector could not be read, and %d not\n",
           posts->mended, posts->shut);
    printf("%d cards, %d cuts, %d wrong\n", cards, cuts, bad);
    memcpy(disk, empty, size);
    return bad != 0;
}
