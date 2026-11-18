/* Fixture helper: pread from an inherited descriptor. Models Android
 * `head -c COUNT /dev/fd/N` semantics on macOS hosts. Compiled by Rust
 * tests; never shipped. */
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc != 3) return 90;
    int descriptor = atoi(argv[1]);
    long count = atol(argv[2]);
    if (count <= 0) return 0;
    char *buffer = malloc((size_t)count);
    if (!buffer) return 91;
    ssize_t total = pread(descriptor, buffer, (size_t)count, 0);
    if (total < 0) return 92;
    fwrite(buffer, 1, (size_t)total, stdout);
    return 0;
}
