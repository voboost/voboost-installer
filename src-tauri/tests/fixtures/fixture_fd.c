/* Fixture helper for fd-relative file probes and unlink on macOS hosts.
 * fixture_fd ACTION PATH  where PATH is /dev/fd/9/NAME and 9 is the shell's
 * open directory descriptor. Actions: unlink, -L (is symlink), -f (is regular
 * file). Compiled by the Rust tests that need it; never shipped. */
#define _ATFILE_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc != 3) return 90;
    const char *action = argv[1];
    const char *path = argv[2];
    if (strncmp(path, "/dev/fd/9/", 10) != 0) return 90;
    const char *name = path + 10;
    int dirfd = 9;

    if (strcmp(action, "unlink") == 0) {
        if (unlinkat(dirfd, name, 0) != 0) return 93;
        return 0;
    }
    struct stat meta;
    if (fstatat(dirfd, name, &meta, AT_SYMLINK_NOFOLLOW) != 0)
        return errno == ENOENT ? 1 : 92;
    if (strcmp(action, "-L") == 0)
        return S_ISLNK(meta.st_mode) ? 0 : 1;
    if (strcmp(action, "-f") == 0)
        return S_ISREG(meta.st_mode) ? 0 : 1;
    return 90;
}
