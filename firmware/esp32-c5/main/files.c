// The card's files, as the store expects files to behave.
//
// The store and SQLite were written for a Unix file system. A card is FAT, and FAT through
// ESP-IDF's own layer differs in ways that are quiet and do harm: a file opened twice has two
// ideas of its size, and the second to be closed writes the wrong one; a file that is deleted
// while it is open has its room given to the next; every file has the number 0, so SQLite
// takes any two for the same; and everything can be read by everybody, which the store
// refuses. So this stands between: it talks to FatFs itself and shows the rest of the
// program a folder, `/card`, where
//
// - a file is open once, however many have it open, each with a place of its own in it;
// - a file that is deleted or replaced while open can still be read and written by those who
//   have it, and is gone when the last closes it (it waits in `/gone`, emptied at each start);
// - renaming onto a file that is there replaces it, and whenever the power goes, that name has
//   the one or the other;
// - every file has a number, and only its owner may read it;
// - a name can have a colon in it, as a DID does. FAT cannot, so that is kept as the private
//   character U+F03A, which is how Cygwin and others do it;
// - a file that is made is in its folder at once, so syncing a folder has nothing to do;
// - the database and its log grow by a megabyte at a time, so that nearly every write is
//   to them alone. FAT keeps no journal of its tables and folders, and a card that spoils the
//   sector it was at when the power went would take the whole folder with it.
//
// What it cannot give on a card that has no room for a journal (`volume.c`): there a file that
// is being renamed when the power goes can be lost, under both of its names. So whoever has to
// keep it says that it is there only once it has its new name, which is how the store does it
// with blobs.
//
// One lock is held for each call. There is one card, so waiting for it is waiting anyway.

#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_vfs.h"
#include "esp_vfs_ops.h"
#include "diskio.h"
#include "ff.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

#include "solarpds.h"

#define FILES 24         // files open at once, by name
#define HANDLES 36       // openings of them
#define NAME 272         // the longest path, in FatFs's form: `0:` and room for a store's
#define GONE "0:/gone"   // where deleted files wait that are still open
#define PIECE 4096       // how much is moved at once between the card and the outside RAM
#define GROWTH (1 << 20) // by how much the database and its log become longer

static const char *TAG = "files";

struct node {
    FIL *file;      // on the chip, with its buffer, and there while the file is open
    char path[NAME];
    int refs;       // openings, and 0 when this place is free
    bool is_dir;
    bool gone;      // deleted: it has a name in `/gone` and goes with the last opening
    ino_t ino;
    time_t changed;
};

struct handle {
    struct node *node; // null when this place is free
    off_t at;
    int flags;
};

struct folder {
    DIR dir; // what ESP-IDF needs to find, first
    FF_DIR open;
    struct dirent entry;
    long at;
    bool root;
};

static struct node *nodes;
static struct handle handles[HANDLES];
static uint8_t *piece;
static unsigned gone_so_far;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

static int fail(int error)
{
    errno = error;
    return -1;
}

static int errno_of(FRESULT res)
{
    switch (res) {
    case FR_OK: return 0;
    case FR_NO_FILE: case FR_NO_PATH: return ENOENT;
    case FR_INVALID_NAME: return EINVAL;
    case FR_DENIED: return EACCES;
    case FR_EXIST: return EEXIST;
    case FR_WRITE_PROTECTED: return EROFS;
    case FR_LOCKED: return EBUSY;
    case FR_NOT_ENOUGH_CORE: return ENOMEM;
    case FR_TOO_MANY_OPEN_FILES: return ENFILE;
    default: return EIO;
    }
}

static int done(FRESULT res)
{
    return res == FR_OK ? 0 : fail(errno_of(res));
}

// The same for what makes a file or a folder: FatFs refuses in one way for all it cannot do,
// and here that is that there is no room.
static int errno_of_new(FRESULT res)
{
    return res == FR_DENIED ? ENOSPC : errno_of(res);
}

// The card's form of a path under `/card`. What FAT has no room for in a name becomes the
// private character with the same last byte: `:` is U+F03A, three bytes in UTF-8.
static int to_card(const char *path, char out[NAME])
{
    size_t n = 2;
    memcpy(out, "0:", 2);
    for (const char *p = path; *p; p++) {
        bool special = strchr("\"*:<>?|\\", *p) != NULL;
        if (n + (special ? 3 : 1) >= NAME) {
            return ENAMETOOLONG;
        }
        if (special) {
            out[n++] = 0xef;
            out[n++] = 0x80 | (*p >> 6);
            out[n++] = 0x80 | (*p & 0x3f);
        } else if (*p != '/' || out[n - 1] != '/') {
            out[n++] = *p;
        }
    }
    if (n > 3 && out[n - 1] == '/') {
        n--;
    }
    if (n == 2) {
        out[n++] = '/';
    }
    out[n] = 0;
    return 0;
}

// And back, for a name read out of a folder.
static void from_card(const char *name, char *out, size_t room)
{
    size_t n = 0;
    while (*name && n + 1 < room) {
        const uint8_t *b = (const uint8_t *)name;
        if (b[0] == 0xef && (b[1] == 0x80 || b[1] == 0x81) && (b[2] & 0xc0) == 0x80) {
            out[n++] = (char)((b[1] & 1) << 6 | (b[2] & 0x3f));
            name += 3;
        } else {
            out[n++] = *name++;
        }
    }
    out[n] = 0;
}

static bool is_root(const char *path)
{
    return strcmp(path, "0:/") == 0;
}

static struct node *open_at(const char *path)
{
    for (int i = 0; i < FILES; i++) {
        // FAT does not tell `a` from `A`, so neither may this.
        if (nodes[i].refs && !nodes[i].gone && strcasecmp(nodes[i].path, path) == 0) {
            return &nodes[i];
        }
    }
    return NULL;
}

static bool is_ready(void)
{
    return solarpds_volume_ready() == ESP_OK;
}

static bool too_large; // whether that is why the last change failed

// What makes or takes a name goes between these two: if any of it fails, nothing of it is left.
// FatFs leaves a folder with room it has taken and not cleared, or half a name.
static FRESULT begin(void)
{
    return solarpds_volume_hold() == ESP_OK ? FR_OK : FR_DISK_ERR;
}

static FRESULT end(FRESULT res)
{
    if (res == FR_OK && solarpds_volume_release() != ESP_OK) {
        res = FR_DISK_ERR;
    }
    if (res != FR_OK) {
        too_large = solarpds_volume_undo();
    }
    return res;
}

static FRESULT open_file(const char *path, BYTE how, FIL **out);
static FRESULT close_for_good(FIL *file);
static FRESULT shorten(FIL *file, FSIZE_t end);

// Deletes a file or an empty folder. If that is too much for one change, since each cluster it
// has is a part of it, a file is emptied first, and an empty one is left if the rest fails. A
// folder loses its name first.
static FRESULT delete(const char *path)
{
    FRESULT res = begin();
    too_large = false;
    if (res == FR_OK) {
        res = end(f_unlink(path));
    }
    if (res == FR_OK || !too_large) {
        return res;
    }
    FIL *file;
    if (open_file(path, FA_OPEN_EXISTING, &file) != FR_OK) {
        return f_unlink(path);
    }
    res = shorten(file, 0);
    close_for_good(file);
    return res == FR_OK ? delete(path) : res;
}

// A number for the file at `path`: the same each time it is asked for, and never that of
// another file that is open, which is all that anybody here compares it with.
static ino_t number_for(const char *path)
{
    const struct node *here = open_at(path);
    if (here) {
        return here->ino;
    }
    uint32_t hash = 2166136261u;
    for (const char *p = path; *p; p++) {
        hash = (hash ^ (uint8_t)tolower((unsigned char)*p)) * 16777619u;
    }
    ino_t ino = (ino_t)(hash ^ hash >> 16);
    for (int i = 0; i < FILES; i++) {
        if (ino == 0 || (nodes[i].refs && nodes[i].ino == ino)) {
            ino++;
            i = -1;
        }
    }
    return ino;
}

static time_t time_of(const FILINFO *info)
{
    if (info->fdate == 0) {
        return 0;
    }
    struct tm tm = {
        .tm_year = (info->fdate >> 9) + 80,
        .tm_mon = ((info->fdate >> 5) & 15) - 1,
        .tm_mday = info->fdate & 31,
        .tm_hour = info->ftime >> 11,
        .tm_min = (info->ftime >> 5) & 63,
        .tm_sec = (info->ftime & 31) * 2,
    };
    return mktime(&tm);
}

static void fill(struct stat *st, bool is_dir, off_t size, ino_t ino, time_t changed)
{
    memset(st, 0, sizeof *st);
    st->st_dev = 1;
    st->st_ino = ino;
    st->st_mode = is_dir ? S_IFDIR | 0700 : S_IFREG | 0600;
    st->st_nlink = 1;
    st->st_size = size;
    st->st_blksize = PIECE;
    st->st_blocks = (size + 511) / 512;
    st->st_atime = st->st_mtime = st->st_ctime = changed;
}

static int look_up(const char *path, struct stat *st)
{
    if (is_root(path)) {
        fill(st, true, 0, 1, 0);
        return 0;
    }
    const struct node *node = open_at(path);
    if (node) {
        fill(st, node->is_dir, node->is_dir ? 0 : f_size(node->file), node->ino, node->changed);
        return 0;
    }
    FILINFO info;
    FRESULT res = f_stat(path, &info);
    if (res != FR_OK) {
        return errno_of(res);
    }
    fill(st, info.fattrib & AM_DIR, info.fsize, number_for(path), time_of(&info));
    return 0;
}

// FatFs writes a file's entry in its folder again at each sync after a write, for the time of
// the change, and the entries of the files beside it are in the same sector. A write that
// makes the file no longer changes nothing that has to be there. So it is told that nothing
// has changed, and `settle` does the rest: to write to the database in place then touches only
// the database, and the power can go in the middle of it without harm to the folder.
#define FA_MODIFIED 0x40 // as in ff.c, which does not say so in ff.h
#define FA_DIRTY 0x80

static FRESULT write_in(FIL *file, const void *from, UINT size, UINT *put)
{
    if (!is_ready()) {
        return FR_DISK_ERR;
    }
    FSIZE_t before = f_size(file);
    bool modified = file->flag & FA_MODIFIED;
    FRESULT res = f_write(file, from, size, put);
    if (f_size(file) != before) {
        file->flag |= FA_MODIFIED; // which it does not say of a write that failed on its way
    } else if (!modified) {
        file->flag &= (BYTE)~FA_MODIFIED;
    }
    return res;
}

// `f_sync`, which takes a file for settled even if it could not write its folder entry.
static FRESULT sync_entry(FIL *file)
{
    FRESULT res = !(file->flag & FA_MODIFIED) || is_ready() ? f_sync(file) : FR_DISK_ERR;
    if (res != FR_OK) {
        file->flag |= FA_MODIFIED;
    }
    return res;
}

// Puts aside the sector that is still to be written of a file, once the card has failed. FatFs
// would write it before it reads anything else of that file, so of a card that takes no more
// writes nothing could be read. It must not be lost: a write before this one may have put its
// end there and been told that it is written. SQLite then goes by that until the next sync.
static void put_aside(FIL *file)
{
    if ((file->flag & FA_DIRTY) && solarpds_volume_owe(file->buf, file->sect)) {
        file->flag &= (BYTE)~FA_DIRTY;
        file->fptr = 0;
        file->sect = 0;
    }
}

static FRESULT settle(FIL *file)
{
    FRESULT res = !solarpds_volume_owes() || is_ready() ? FR_OK : FR_DISK_ERR;
    if (res == FR_OK && !(file->flag & FA_MODIFIED) && (file->flag & FA_DIRTY)) {
        if (disk_write(file->obj.fs->pdrv, file->buf, file->sect, 1) == RES_OK) {
            file->flag &= (BYTE)~FA_DIRTY;
        } else {
            res = FR_DISK_ERR;
        }
    }
    if (res == FR_OK) {
        res = sync_entry(file);
    }
    // What the card refused of this file may wait since before it was opened.
    if (res == FR_OK && disk_ioctl(file->obj.fs->pdrv, CTRL_SYNC, NULL) != RES_OK) {
        res = FR_DISK_ERR;
    }
    if (res != FR_OK) {
        put_aside(file);
    }
    return res;
}

// After an error of the card FatFs refuses everything with that file until it is opened
// again, and the database is never closed. So the next to come may try again: from the start
// of the file, and with nothing in its buffer unless that has yet to be written.
static void forgive(FIL *file)
{
    if (file->err == FR_DISK_ERR) {
        file->err = 0;
        file->fptr = 0;
        if (!(file->flag & FA_DIRTY)) {
            file->sect = 0;
        }
    }
}

// Closes a file and gives its buffer back, whatever the card says: FatFs would keep the file
// locked until the next start. What cannot be written is given up, the data before the entry.
// If the card takes no writes FatFs must not begin with the entry: it would read no other
// folder and no table before that is written.
static FRESULT close_for_good(FIL *file)
{
    FRESULT res = settle(file);
    if (!is_ready()) {
        file->flag &= (BYTE)~(FA_MODIFIED | FA_DIRTY);
    }
    if (f_close(file) != FR_OK) {
        file->flag &= (BYTE)~FA_DIRTY;
        if (f_close(file) != FR_OK) {
            file->flag &= (BYTE)~FA_MODIFIED;
            f_close(file);
        }
    }
    free(file);
    return res;
}

// Lets go of a file, and deletes it if its name is gone already.
static FRESULT let_go(struct node *node)
{
    if (--node->refs) {
        return FR_OK;
    }
    FRESULT res = node->is_dir ? FR_OK : close_for_good(node->file);
    node->file = NULL;
    if (node->gone) {
        delete(node->path);
    }
    return res;
}

// Lets go of a file that there is not after all, since the change that made it was undone.
static void forget(FIL **file)
{
    (*file)->flag &= (BYTE)~(FA_MODIFIED | FA_DIRTY);
    f_close(*file);
    free(*file);
    *file = NULL;
}

// Opens a file by itself, or makes it within a change that is begun, and sees to it that it is in
// its folder.
static FRESULT open_within(const char *path, BYTE how, FIL **out)
{
    *out = heap_caps_malloc(sizeof(FIL), MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!*out) {
        return FR_NOT_ENOUGH_CORE;
    }
    FRESULT res = f_open(*out, path, FA_READ | FA_WRITE | how);
    if (res != FR_OK) {
        free(*out);
        *out = NULL;
        return res;
    }
    res = sync_entry(*out);
    if (res != FR_OK) {
        forget(out);
    }
    return res;
}

// The same, with a change of its own for a file that is made.
static FRESULT open_file(const char *path, BYTE how, FIL **out)
{
    bool makes = how != FA_OPEN_EXISTING;
    *out = NULL;
    FRESULT res = makes ? begin() : FR_OK;
    if (res == FR_OK) {
        res = open_within(path, how, out);
        res = makes ? end(res) : res;
    }
    if (res != FR_OK && *out) {
        forget(out);
    }
    return res;
}

// What a folder entry says of where a file's data is.
struct data {
    DWORD first; // cluster, or 0 if there is none
    FSIZE_t size;
};

static struct data data_of(const FIL *file)
{
    return (struct data) { .first = file->obj.sclust, .size = file->obj.objsize };
}

// Makes a file's entry name this data, in one write of one sector.
static FRESULT set_data(FIL *file, struct data data)
{
    file->obj.sclust = data.first;
    file->obj.objsize = data.size;
    file->fptr = 0;
    file->sect = 0;
    file->flag |= FA_MODIFIED;
    return sync_entry(file);
}

// Gives a file another name, and takes that from whoever has it.
//
// FatFs's own way is to write the new entry and then take the old one away. If the power goes
// between the two, both name the same data, and to delete either gives away the room of the
// other. Here the data goes from one entry to the other, and is never in two, nor in none:
//
// 1. the new name is there, with an empty file or with the one to be replaced;
// 2. the old name's entry loses the data;
// 3. the new name's entry gets it, in place of what it had;
// 4. what it had is given up, or goes to an entry in `/gone` if somebody has it open;
// 5. the old name goes, with nothing left behind it.
//
// The first three are one change to the card. So whoever finds the new name finds the file, and
// never an empty one that nobody has written. If the power goes after one of the others, what can be
// left over is an empty file under the old name, or room that is nobody's.
static FRESULT rename_file(const char *from, const char *to)
{
    struct node *mover = open_at(from), *other = open_at(to);
    FIL *old = mover ? mover->file : NULL, *new = other ? other->file : NULL, *kept = NULL;
    char aside[NAME];
    FILINFO info;
    FRESULT res = other ? FR_OK : f_stat(to, &info);
    bool makes = res == FR_NO_FILE;
    if (res != FR_OK && !makes) {
        return res; // whether there is one is not known
    }
    if (mover) {
        forgive(old);
    }
    if (other) {
        forgive(new);
    }
    res = mover ? settle(old) : open_file(from, FA_OPEN_EXISTING, &old);
    if (res == FR_OK && !makes) {
        res = other ? settle(new) : open_file(to, FA_OPEN_EXISTING, &new);
    }
    if (res == FR_OK && other) {
        snprintf(aside, sizeof aside, GONE "/%u", ++gone_so_far);
        res = open_file(aside, FA_CREATE_ALWAYS, &kept);
    }
    struct data ours, theirs = {0}, none = {0};
    if (res == FR_OK) {
        ours = data_of(old);
        theirs = makes ? none : data_of(new);
        res = begin();
        if (res == FR_OK) {
            res = makes ? open_within(to, FA_CREATE_NEW, &new) : FR_OK;
            if (res == FR_OK) {
                res = set_data(old, none);
            }
            if (res == FR_OK) {
                res = set_data(new, ours);
            }
            res = end(res);
            if (res != FR_OK) {
                // The card has it so already, unless it has no journal.
                if (new && makes && solarpds_volume_undoes()) {
                    forget(&new);
                } else if (new) {
                    set_data(new, theirs);
                }
                set_data(old, ours);
            }
        }
    }
    if (res != FR_OK) {
        // As it was, as far as the card lets it.
        if (old && !mover) {
            close_for_good(old);
        }
        if (new && !other) {
            close_for_good(new);
            if (makes) {
                delete(to);
            }
        }
        if (kept) {
            close_for_good(kept);
            delete(aside);
        }
        return res;
    }
    if (other) {
        // Whatever comes of this write, those who have it open go on with the data.
        set_data(kept, theirs);
        other->file = kept;
        other->gone = true;
        strcpy(other->path, aside);
    } else if (theirs.first) {
        // This gives up the clusters that the file in hand has, so it is handed those.
        old->obj.sclust = theirs.first;
        old->obj.objsize = theirs.size ? theirs.size : 1;
        if (is_ready()) {
            f_truncate(old);
        }
        old->obj.sclust = 0;
        old->obj.objsize = 0;
        old->flag &= (BYTE)~FA_MODIFIED;
    }
    close_for_good(old);
    if (delete(from) != FR_OK) {
        delete(from); // the data is elsewhere by now, so there is no way back
    }
    if (mover) {
        mover->file = new;
        strcpy(mover->path, to);
    } else {
        close_for_good(new);
    }
    return FR_OK;
}

// Takes the name `path` away from the file that has it.
static FRESULT remove_name(const char *path)
{
    struct node *node = open_at(path);
    if (!node || node->is_dir) {
        return delete(path);
    }
    char aside[NAME];
    snprintf(aside, sizeof aside, GONE "/%u", ++gone_so_far);
    FRESULT res = rename_file(path, aside);
    if (res == FR_OK) {
        node->gone = true;
    }
    return res;
}

// Makes a file end at `end`, which is before where it ends now. FatFs gives up the file's
// room first and corrects its folder entry after that. If the power goes between the two, the
// entry promises more than there is, and whoever writes there later is refused. So the entry
// goes first here: what can be left over is room that is nobody's.
static FRESULT shorten(FIL *file, FSIZE_t end)
{
    forgive(file);
    FRESULT res = is_ready() ? f_lseek(file, end) : FR_DISK_ERR;
    if (res == FR_OK) {
        FSIZE_t size = file->obj.objsize;
        DWORD first = file->obj.sclust;
        file->obj.objsize = end;
        file->obj.sclust = end ? first : 0;
        file->flag |= FA_MODIFIED;
        res = f_sync(file);
        file->obj.objsize = size;
        file->obj.sclust = first;
        if (res == FR_OK && !is_ready()) {
            res = FR_DISK_ERR;
        }
        if (res != FR_OK) {
            file->flag |= FA_MODIFIED; // the entry has to say again what is so
        }
    }
    if (res == FR_OK) {
        res = f_truncate(file);
    }
    if (res == FR_OK) {
        res = sync_entry(file);
    }
    if (res != FR_OK) {
        put_aside(file);
    }
    return res;
}

// Fills the file with zeros from its end up to `end`: a file made longer reads as zeros
// there, and FAT would show what the card held before.
static FRESULT lengthen(struct node *node, off_t end)
{
    FRESULT res = f_lseek(node->file, f_size(node->file));
    memset(piece, 0, PIECE);
    while (res == FR_OK && f_size(node->file) < end) {
        off_t left = end - f_size(node->file);
        UINT put = 0, want = left < PIECE ? left : PIECE;
        res = write_in(node->file, piece, want, &put);
        if (res == FR_OK && put < want) {
            return FR_DENIED;
        }
    }
    return res;
}

// How long to make a file that has to be `size` long. SQLite knows by itself where its data
// ends, in the database by a number in its first page and in the log by checksums, and
// offers to have files grow like this where it is asked to (`SQLITE_FCNTL_CHUNK_SIZE`).
static off_t length_for(const struct node *node, off_t size)
{
    const char *kind = strstr(node->path, ".db");
    if (size > 0 && kind && (!kind[3] || strcmp(kind + 3, "-wal") == 0)
        && size <= INT32_MAX - GROWTH) {
        return (size + GROWTH - 1) / GROWTH * GROWTH;
    }
    return size;
}

static struct handle *handle_of(int fd)
{
    return fd >= 0 && fd < HANDLES && handles[fd].node ? &handles[fd] : NULL;
}

static int do_open(const char *card, int flags)
{
    int fd = 0;
    while (fd < HANDLES && handles[fd].node) {
        fd++;
    }
    if (fd == HANDLES) {
        return fail(ENFILE);
    }
    bool writes = (flags & O_ACCMODE) != O_RDONLY;
    struct node *node = open_at(card);
    if (node) {
        if ((flags & O_CREAT) && (flags & O_EXCL)) {
            return fail(EEXIST);
        }
        if (node->is_dir && writes) {
            return fail(EISDIR);
        }
    } else {
        for (int i = 0; i < FILES && !node; i++) {
            node = nodes[i].refs ? NULL : &nodes[i];
        }
        if (!node) {
            return fail(ENFILE);
        }
        FILINFO info = {0};
        bool root = is_root(card);
        FRESULT res = root ? FR_OK : f_stat(card, &info);
        if (res != FR_OK && res != FR_NO_FILE) {
            return done(res);
        }
        bool there = res == FR_OK;
        bool is_dir = root || (there && (info.fattrib & AM_DIR));
        if (!there && !(flags & O_CREAT)) {
            return fail(ENOENT);
        }
        if (there && (flags & O_CREAT) && (flags & O_EXCL)) {
            return fail(EEXIST);
        }
        if (is_dir && writes) {
            return fail(EISDIR);
        }
        node->ino = root ? 1 : number_for(card);
        node->is_dir = is_dir;
        node->gone = false;
        node->changed = there ? time_of(&info) : time(NULL);
        if (!is_dir) {
            res = open_file(card, there ? FA_OPEN_EXISTING : FA_CREATE_NEW, &node->file);
            if (res != FR_OK) {
                return fail(there ? errno_of(res) : errno_of_new(res));
            }
        }
        strcpy(node->path, card);
    }
    node->refs++;
    if ((flags & O_TRUNC) && writes && !node->is_dir && f_size(node->file)) {
        FRESULT res = shorten(node->file, 0);
        if (res != FR_OK) {
            let_go(node);
            return done(res);
        }
        node->changed = time(NULL);
    }
    handles[fd] = (struct handle) { .node = node, .at = 0, .flags = flags };
    return fd;
}

static int files_open(void *ctx, const char *path, int flags, int mode)
{
    char card[NAME];
    int error = to_card(path, card);
    if (error) {
        return fail(error);
    }
    pthread_mutex_lock(&lock);
    int fd = do_open(card, flags);
    pthread_mutex_unlock(&lock);
    return fd;
}

static int files_close(void *ctx, int fd)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    int error = EBADF;
    if (handle) {
        error = errno_of(let_go(handle->node));
        handle->node = NULL;
    }
    pthread_mutex_unlock(&lock);
    return error ? fail(error) : 0;
}

// Who may write to a store's log: everybody, one task, or nobody.
static enum solarpds_who writers = EVERYBODY;
static TaskHandle_t writer;

static bool may_write(const struct node *node)
{
    size_t length = strlen(node->path);
    return writers == EVERYBODY || length < 4 || strcmp(node->path + length - 4, "-wal") != 0
           || (writers == ONLY_ME && writer == xTaskGetCurrentTaskHandle());
}

void solarpds_files_log_for(enum solarpds_who who)
{
    pthread_mutex_lock(&lock);
    writers = who;
    writer = xTaskGetCurrentTaskHandle();
    pthread_mutex_unlock(&lock);
}

// Reads or writes at a place. It goes by way of a piece of RAM on the chip: the card is
// read by hardware that cannot reach the outside RAM, and ESP-IDF would otherwise take such
// a buffer one sector at a time.
static ssize_t move(struct handle *handle, void *to, const void *from, size_t size, off_t at)
{
    struct node *node = handle->node;
    if (node->is_dir) {
        return fail(EISDIR);
    }
    // Two gigabytes is the end here: ESP-IDF's `off_t` has 32 bits.
    _Static_assert(sizeof(off_t) == 4, "a place in a file has 32 bits");
    if (at < 0 || (from && size > (size_t)(INT32_MAX - at))) {
        return fail(from ? EFBIG : EINVAL);
    }
    if (from && !may_write(node)) {
        return fail(EROFS);
    }
    if (from ? (handle->flags & O_ACCMODE) == O_RDONLY : (handle->flags & O_ACCMODE) == O_WRONLY) {
        return fail(EBADF);
    }
    forgive(node->file);
    FRESULT res = FR_OK;
    if (from && at + size > f_size(node->file)) {
        // Up to where the write begins, or past where it ends if this grows by more.
        off_t length = length_for(node, at + size);
        if (length > at + size || at > f_size(node->file)) {
            res = lengthen(node, length > at + size ? length : at);
            if (res == FR_DENIED && f_size(node->file) >= at + size) {
                res = FR_OK; // there was no room for a megabyte, but there is for this
            }
        }
    }
    size_t moved = 0;
    if (res == FR_OK && (from || at < f_size(node->file))) {
        res = f_lseek(node->file, at);
        while (res == FR_OK && moved < size) {
            // Up to the next whole piece, so that all but the first and last are aligned.
            UINT want = PIECE - (at + moved) % PIECE, got = 0;
            if (want > size - moved) {
                want = size - moved;
            }
            if (from) {
                memcpy(piece, (const uint8_t *)from + moved, want);
                res = write_in(node->file, piece, want, &got);
            } else {
                res = f_read(node->file, piece, want, &got);
                memcpy((uint8_t *)to + moved, piece, got);
            }
            moved += got;
            if (got < want) {
                break;
            }
        }
    }
    if (res != FR_OK && (node->file->flag & FA_DIRTY)) {
        put_aside(node->file);
        if (!from && !(node->file->flag & FA_DIRTY)) {
            // That may be all that was in the way of the rest.
            ssize_t more = move(handle, (uint8_t *)to + moved, NULL, size - moved, at + moved);
            return more >= 0 ? moved + more : moved ? moved : more;
        }
    }
    if (from) {
        node->changed = time(NULL);
        if (res == FR_OK && moved < size && moved == 0) {
            return fail(ENOSPC);
        }
    }
    if (from && res == FR_DENIED) {
        return fail(ENOSPC);
    }
    if (res == FR_OK || moved) {
        return moved;
    }
    // SQLite takes `EIO` from a read for damage to its file, and other errors for errors.
    return fail(!from && res == FR_DISK_ERR ? ENODEV : errno_of(res));
}

static ssize_t files_pread(void *ctx, int fd, void *to, size_t size, off_t at)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    ssize_t moved = handle ? move(handle, to, NULL, size, at) : fail(EBADF);
    pthread_mutex_unlock(&lock);
    return moved;
}

static ssize_t files_pwrite(void *ctx, int fd, const void *from, size_t size, off_t at)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    ssize_t moved = handle ? move(handle, NULL, from, size, at) : fail(EBADF);
    pthread_mutex_unlock(&lock);
    return moved;
}

static ssize_t files_read(void *ctx, int fd, void *to, size_t size)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    ssize_t moved = handle ? move(handle, to, NULL, size, handle->at) : fail(EBADF);
    if (moved > 0) {
        handle->at += moved;
    }
    pthread_mutex_unlock(&lock);
    return moved;
}

static ssize_t files_write(void *ctx, int fd, const void *from, size_t size)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    ssize_t moved = -1;
    if (!handle) {
        errno = EBADF;
    } else {
        if ((handle->flags & O_APPEND) && !handle->node->is_dir) {
            handle->at = f_size(handle->node->file);
        }
        moved = move(handle, NULL, from, size, handle->at);
        if (moved > 0) {
            handle->at += moved;
        }
    }
    pthread_mutex_unlock(&lock);
    return moved;
}

static off_t files_lseek(void *ctx, int fd, off_t by, int from)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    off_t at = -1;
    if (!handle) {
        errno = EBADF;
    } else {
        off_t base = from == SEEK_SET ? 0
                   : from == SEEK_CUR ? handle->at
                   : handle->node->is_dir ? 0 : (off_t)f_size(handle->node->file);
        if (base + by < 0) {
            errno = EINVAL;
        } else {
            at = handle->at = base + by;
        }
    }
    pthread_mutex_unlock(&lock);
    return at;
}

static int files_fsync(void *ctx, int fd)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    int error = 0;
    if (!handle) {
        error = EBADF;
    } else if (!handle->node->is_dir) {
        error = errno_of(settle(handle->node->file));
    }
    pthread_mutex_unlock(&lock);
    return error ? fail(error) : 0;
}

static int files_fstat(void *ctx, int fd, struct stat *st)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    if (handle) {
        const struct node *node = handle->node;
        fill(st, node->is_dir, node->is_dir ? 0 : f_size(node->file), node->ino, node->changed);
    }
    pthread_mutex_unlock(&lock);
    return handle ? 0 : fail(EBADF);
}

static int files_stat(void *ctx, const char *path, struct stat *st)
{
    char card[NAME];
    int error = to_card(path, card);
    if (!error) {
        pthread_mutex_lock(&lock);
        error = look_up(card, st);
        pthread_mutex_unlock(&lock);
    }
    return error ? fail(error) : 0;
}

static int files_access(void *ctx, const char *path, int how)
{
    struct stat st;
    return files_stat(ctx, path, &st);
}

static int files_unlink(void *ctx, const char *path)
{
    char card[NAME];
    int error = to_card(path, card);
    if (!error) {
        pthread_mutex_lock(&lock);
        struct stat st;
        error = look_up(card, &st);
        if (!error) {
            error = S_ISDIR(st.st_mode) ? EISDIR : errno_of(remove_name(card));
        }
        pthread_mutex_unlock(&lock);
    }
    return error ? fail(error) : 0;
}

static int do_rename(const char *from, const char *to)
{
    struct stat what, there;
    int error = look_up(from, &what);
    if (error) {
        return error;
    }
    if (S_ISDIR(what.st_mode)) {
        // An open file knows the way to itself, and that would be another. Nobody here renames
        // a folder that is in use, and FatFs would let them.
        size_t length = strlen(from);
        for (int i = 0; i < FILES; i++) {
            if (nodes[i].refs && strncasecmp(nodes[i].path, from, length) == 0
                && (nodes[i].path[length] == '/' || !nodes[i].path[length])) {
                return EBUSY;
            }
        }
        FRESULT res = begin();
        return errno_of_new(res == FR_OK ? end(f_rename(from, to)) : res);
    }
    if (strcasecmp(from, to) == 0) {
        return 0; // one name to FAT
    }
    if (look_up(to, &there) == 0 && S_ISDIR(there.st_mode)) {
        return EISDIR;
    }
    return errno_of_new(rename_file(from, to));
}

static int files_rename(void *ctx, const char *from, const char *to)
{
    char card_from[NAME], card_to[NAME];
    int error = to_card(from, card_from);
    if (!error) {
        error = to_card(to, card_to);
    }
    if (!error) {
        pthread_mutex_lock(&lock);
        error = do_rename(card_from, card_to);
        pthread_mutex_unlock(&lock);
    }
    return error ? fail(error) : 0;
}

static int set_length(struct handle *handle, off_t length)
{
    struct node *node = handle->node;
    if (node->is_dir || length < 0) {
        return EINVAL;
    }
    forgive(node->file);
    FRESULT res = FR_OK;
    off_t size = f_size(node->file), wanted = length;
    length = length_for(node, length);
    if (wanted <= size && length > size) {
        length = size; // nobody asked for more, and there may be no room for it
    }
    if (length > size) {
        res = lengthen(node, length);
        if (res == FR_DENIED) {
            if (f_size(node->file) < wanted) {
                return ENOSPC;
            }
            res = FR_OK; // there was no room for more than what was asked for
        }
        if (res != FR_OK) {
            put_aside(node->file);
        }
    } else if (length < size) {
        res = shorten(node->file, length);
    }
    node->changed = time(NULL);
    return errno_of(res);
}

static int files_ftruncate(void *ctx, int fd, off_t length)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    int error = handle ? set_length(handle, length) : EBADF;
    pthread_mutex_unlock(&lock);
    return error ? fail(error) : 0;
}

static FRESULT make_folder(const char *path)
{
    FRESULT res = begin();
    return res == FR_OK ? end(f_mkdir(path)) : res;
}

static int files_mkdir(void *ctx, const char *path, mode_t mode)
{
    char card[NAME];
    int error = to_card(path, card);
    if (!error) {
        pthread_mutex_lock(&lock);
        error = is_root(card) ? EEXIST : errno_of_new(make_folder(card));
        pthread_mutex_unlock(&lock);
    }
    return error ? fail(error) : 0;
}

static int files_rmdir(void *ctx, const char *path)
{
    char card[NAME];
    int error = to_card(path, card);
    if (!error) {
        pthread_mutex_lock(&lock);
        struct stat st;
        error = look_up(card, &st);
        if (!error) {
            FRESULT res = S_ISDIR(st.st_mode) ? delete(card) : FR_OK;
            // The one thing FatFs refuses here for is that there is something in it.
            error = !S_ISDIR(st.st_mode) ? ENOTDIR : res == FR_DENIED ? ENOTEMPTY : errno_of(res);
            struct node *node = error ? NULL : open_at(card);
            if (node) {
                node->path[0] = 0; // whoever has it open has a folder without a name
            }
        }
        pthread_mutex_unlock(&lock);
    }
    return error ? fail(error) : 0;
}

static DIR *files_opendir(void *ctx, const char *path)
{
    char card[NAME];
    int error = to_card(path, card);
    struct folder *folder = error ? NULL : calloc(1, sizeof *folder);
    if (!error && !folder) {
        error = ENOMEM;
    }
    if (!error) {
        pthread_mutex_lock(&lock);
        folder->root = is_root(card);
        error = errno_of(f_opendir(&folder->open, card));
        pthread_mutex_unlock(&lock);
    }
    if (error) {
        free(folder);
        errno = error;
        return NULL;
    }
    return &folder->dir;
}

static int files_readdir_r(void *ctx, DIR *dir, struct dirent *entry, struct dirent **out)
{
    struct folder *folder = (struct folder *)dir;
    FILINFO info;
    FRESULT res;
    *out = NULL;
    pthread_mutex_lock(&lock);
    do {
        res = f_readdir(&folder->open, &info);
    } while (res == FR_OK && folder->root && strcasecmp(info.fname, GONE + 3) == 0);
    pthread_mutex_unlock(&lock);
    if (res == FR_OK && info.fname[0]) {
        folder->at++;
        entry->d_ino = 1; // nobody asks a listing for it, and to know it takes the whole path
        entry->d_type = info.fattrib & AM_DIR ? DT_DIR : DT_REG;
        from_card(info.fname, entry->d_name, sizeof entry->d_name);
        *out = entry;
    }
    return errno_of(res);
}

static struct dirent *files_readdir(void *ctx, DIR *dir)
{
    struct dirent *out;
    int error = files_readdir_r(ctx, dir, &((struct folder *)dir)->entry, &out);
    if (error) {
        errno = error;
    }
    return out;
}

static long files_telldir(void *ctx, DIR *dir)
{
    return ((struct folder *)dir)->at;
}

static void files_seekdir(void *ctx, DIR *dir, long at)
{
    struct folder *folder = (struct folder *)dir;
    struct dirent *entry = &folder->entry, *out = entry;
    if (at < folder->at) {
        pthread_mutex_lock(&lock);
        f_rewinddir(&folder->open);
        pthread_mutex_unlock(&lock);
        folder->at = 0;
    }
    while (out && folder->at < at) {
        files_readdir_r(ctx, dir, entry, &out);
    }
}

static int files_closedir(void *ctx, DIR *dir)
{
    pthread_mutex_lock(&lock);
    f_closedir(&((struct folder *)dir)->open);
    pthread_mutex_unlock(&lock);
    free(dir);
    return 0;
}

// One program has the card, so there is nobody to lock a file against. SQLite keeps its
// own connections apart by itself (`unix-excl`).
static int files_fcntl(void *ctx, int fd, int what, int arg)
{
    pthread_mutex_lock(&lock);
    struct handle *handle = handle_of(fd);
    int flags = handle ? handle->flags : 0;
    pthread_mutex_unlock(&lock);
    if (!handle) {
        return fail(EBADF);
    }
    switch (what) {
    case F_GETFL:
        return flags;
    case F_GETLK:
        ((struct flock *)arg)->l_type = F_UNLCK;
        return 0;
    case F_GETFD: case F_SETFD: case F_SETFL: case F_SETLK: case F_SETLKW:
        return 0;
    default:
        return fail(EINVAL);
    }
}

static const esp_vfs_dir_ops_t dir_ops = {
    .stat_p = files_stat,
    .unlink_p = files_unlink,
    .rename_p = files_rename,
    .opendir_p = files_opendir,
    .readdir_p = files_readdir,
    .readdir_r_p = files_readdir_r,
    .telldir_p = files_telldir,
    .seekdir_p = files_seekdir,
    .closedir_p = files_closedir,
    .mkdir_p = files_mkdir,
    .rmdir_p = files_rmdir,
    .access_p = files_access,
    .ftruncate_p = files_ftruncate,
};

static const esp_vfs_fs_ops_t ops = {
    .open_p = files_open,
    .close_p = files_close,
    .read_p = files_read,
    .write_p = files_write,
    .pread_p = files_pread,
    .pwrite_p = files_pwrite,
    .lseek_p = files_lseek,
    .fsync_p = files_fsync,
    .fstat_p = files_fstat,
    .fcntl_p = files_fcntl,
    .dir = &dir_ops,
};

// Empties `/gone` of what was open when the power went.
static FRESULT empty_gone(void)
{
    FRESULT res = make_folder(GONE);
    if (res != FR_EXIST) {
        return res;
    }
    FF_DIR dir;
    FILINFO info;
    char path[NAME];
    res = f_opendir(&dir, GONE);
    while (res == FR_OK) {
        res = f_readdir(&dir, &info);
        if (res != FR_OK || !info.fname[0]) {
            break;
        }
        snprintf(path, sizeof path, GONE "/%s", info.fname);
        delete(path);
    }
    f_closedir(&dir);
    return res;
}

void solarpds_files_end(void)
{
    pthread_mutex_lock(&lock);
}

esp_err_t solarpds_files_start(const char *at)
{
    // What the card is read into has to be on the chip; the names need not be.
    nodes = heap_caps_calloc(FILES, sizeof *nodes, MALLOC_CAP_SPIRAM);
    piece = heap_caps_malloc(PIECE, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!nodes || !piece) {
        return ESP_ERR_NO_MEM;
    }
    FRESULT res = empty_gone();
    if (res != FR_OK) {
        // A card that takes no writes any more can still be read.
        ESP_LOGE(TAG, "the card's /gone cannot be made or emptied: %d", res);
    }
    return esp_vfs_register_fs(at, &ops, ESP_VFS_FLAG_CONTEXT_PTR | ESP_VFS_FLAG_STATIC, NULL);
}
