/* Fixture helpers modelling Android stat/test/rm semantics on macOS hosts.
 * fd-relative operations (fstat(9)/fstatat(dirfd)/unlinkat) use real POSIX
 * descriptors so shell fixture scripts observe genuine filesystem behavior.
 * Compiled by the Rust tests that need it; never shipped. */
#define _ATFILE_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* fixture_stat [-L] -c FORMAT [--] PATH [UID_OVERRIDE]
 * FORMAT supports %d %i %u %g %a %h %s. The uid is modelled: entries under
 * the launcher package path or fd-relative probes report uid 1000, others 0;
 * a trailing UID_OVERRIDE replaces the modelled uid entirely (emulator
 * status fixtures use this for the before-foreign case). Path forms:
 * /dev/fd/9 (open directory itself), /dev/fd/9/NAME (fd-relative entry),
 * /dev/fd/3 (open data file), plain host paths. */
static int is_launcher_path(const char *path) {
    return strstr(path, "com.qinggan.app.launcher") != NULL ||
           strncmp(path, "/proc/self/fd/", 14) == 0 ||
           strncmp(path, "/dev/fd/", 7) == 0;
}

int main(int argc, char **argv) {
    int index = 1;
    int follow = 0;
    if (index < argc && strcmp(argv[index], "-L") == 0) { follow = 1; index++; }
    if (index >= argc || strcmp(argv[index], "-c") != 0) return 90;
    index++;
    const char *format = argv[index++];
    if (index < argc && strcmp(argv[index], "--") == 0) index++;
    if (index >= argc) return 90;
    const char *path = argv[index];
    const char *uid_override = index + 1 < argc ? argv[index + 1] : NULL;

    struct stat meta;
    if (strcmp(path, "/dev/fd/9") == 0 || strcmp(path, "/dev/fd/3") == 0) {
        int descriptor = strcmp(path, "/dev/fd/3") == 0 ? 3 : 9;
        if (fstat(descriptor, &meta) != 0) return 91;
    } else if (strncmp(path, "/dev/fd/9/", 10) == 0) {
        int dirfd = 9;
        if (fstatat(dirfd, path + 10, &meta, follow ? 0 : AT_SYMLINK_NOFOLLOW) != 0)
            return errno == ENOENT ? 1 : 92;
    } else {
        if ((follow ? stat : lstat)(path, &meta) != 0) return 1;
    }

    char buffer[512];
    buffer[0] = '\0';
    const char *cursor = format;
    while (*cursor) {
        if (cursor[0] == '%' && cursor[1]) {
            char field[32];
            switch (cursor[1]) {
                case 'd': snprintf(field, sizeof field, "%llu",
                          (unsigned long long)meta.st_dev); break;
                case 'i': snprintf(field, sizeof field, "%llu",
                          (unsigned long long)meta.st_ino); break;
                case 'u': snprintf(field, sizeof field, "%d",
                          uid_override ? atoi(uid_override)
                                       : (is_launcher_path(path) ? 1000 : 0)); break;
                case 'g': snprintf(field, sizeof field, "0"); break;
                case 'a': snprintf(field, sizeof field, "%o",
                          meta.st_mode & 0777); break;
                case 'h': snprintf(field, sizeof field, "%llu",
                          (unsigned long long)meta.st_nlink); break;
                case 's': snprintf(field, sizeof field, "%lld",
                          (long long)meta.st_size); break;
                default: return 90;
            }
            strncat(buffer, field, sizeof buffer - strlen(buffer) - 1);
            cursor += 2;
        } else {
            strncat(buffer, cursor, 1);
            cursor += 1;
        }
    }
    puts(buffer);
    return 0;
}
