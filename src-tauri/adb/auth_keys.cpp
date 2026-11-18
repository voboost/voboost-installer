// Copyright (c) 2026 Voboost contributors. SPDX-License-Identifier: MIT
#include "auth_keys.h"
#include <Security/Security.h>
#include <CoreFoundation/CoreFoundation.h>
#include <array>
#include <string>
#include <vector>
#include <fcntl.h>
#include <unistd.h>
#include <sys/stat.h>
#include <errno.h>
#include <cstring>
#include <limits.h>

namespace {
using Bytes = std::vector<unsigned char>;
std::string base64(const Bytes& data) {
    const char chars[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    for (size_t i = 0; i < data.size(); i += 3) {
        unsigned n = unsigned(data[i]) << 16;
        if (i + 1 < data.size()) n |= unsigned(data[i + 1]) << 8;
        if (i + 2 < data.size()) n |= data[i + 2];
        out += chars[n >> 18]; out += chars[(n >> 12) & 63];
        out += i + 1 < data.size() ? chars[(n >> 6) & 63] : '=';
        out += i + 2 < data.size() ? chars[n & 63] : '=';
    }
    return out;
}
bool atomic_write(const std::string& path, const std::string& data) {
    std::string temp = path + ".XXXXXX";
    int fd = mkstemp(temp.data());
    if (fd < 0) return false;
    bool ok = fchmod(fd, 0600) == 0;
    size_t pos = 0;
    while (ok && pos < data.size()) {
        ssize_t count = write(fd, data.data() + pos, data.size() - pos);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) { ok = false; break; }
        pos += count;
    }
    ok = ok && fsync(fd) == 0;
    close(fd);
    if (ok) ok = link(temp.c_str(), path.c_str()) == 0;
    unlink(temp.c_str());
    return ok;
}
// Repair only permissions on a verified owned, unshared private inode.
// No-follow + FD operations avoid changing a symlink target or a raced path.
bool secure_existing_private(const std::string& path) {
    int fd = open(path.c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0) return false;
    struct stat before{}, after{}, named{};
    bool ok = fstat(fd, &before) == 0 && S_ISREG(before.st_mode) &&
        before.st_uid == getuid() && before.st_nlink == 1;
    if (ok && (before.st_mode & 0777) != 0600) ok = fchmod(fd, 0600) == 0;
    if (ok) ok = fstat(fd, &after) == 0 && S_ISREG(after.st_mode) &&
        after.st_uid == getuid() && after.st_nlink == 1 && (after.st_mode & 0777) == 0600 &&
        lstat(path.c_str(), &named) == 0 && !S_ISLNK(named.st_mode) &&
        named.st_dev == after.st_dev && named.st_ino == after.st_ino;
    close(fd);
    return ok;
}
// SecKey's RSA external representation is PKCS#1 DER. Read only the public n,e.
bool integer(const Bytes& der, size_t& pos, unsigned char tag, Bytes& out) {
    if (pos + 2 > der.size() || der[pos++] != tag) return false;
    size_t len = der[pos++];
    if (len & 128) {
        size_t bytes = len & 127; len = 0;
        if (!bytes || bytes > sizeof(size_t) || pos + bytes > der.size()) return false;
        while (bytes--) len = (len << 8) | der[pos++];
    }
    if (len > der.size() - pos) return false;
    out.assign(der.begin() + pos, der.begin() + pos + len); pos += len;
    return true;
}
std::string adb_public(SecKeyRef private_key) {
    SecKeyRef key = SecKeyCopyPublicKey(private_key);
    if (!key) return {};
    CFErrorRef error = nullptr;
    CFDataRef data = SecKeyCopyExternalRepresentation(key, &error);
    CFRelease(key); if (error) CFRelease(error);
    if (!data) return {};
    Bytes der(CFDataGetBytePtr(data), CFDataGetBytePtr(data) + CFDataGetLength(data));
    CFRelease(data);
    Bytes sequence, modulus, exponent; size_t pos = 0;
    if (!integer(der, pos, 0x30, sequence) || pos != der.size()) return {};
    pos = 0;
    if (!integer(sequence, pos, 2, modulus) || !integer(sequence, pos, 2, exponent) || pos != sequence.size()) return {};
    if (modulus.size() == 257 && modulus[0] == 0) modulus.erase(modulus.begin());
    if (modulus.size() != 256 || exponent.empty() || exponent.size() > 4 || !(modulus.back() & 1)) return {};
    std::array<uint32_t, 64> n{}, rr{};
    for (size_t i = 0; i < 256; ++i) n[i / 4] |= uint32_t(modulus[255-i]) << (8 * (i % 4));
    uint32_t inverse = 1;
    for (int i = 0; i < 5; ++i) inverse *= 2 - n[0] * inverse;
    // R^2 mod n for R=2^2048, using bounded 64-limb doubling.
    rr[0] = 1;
    for (int bit = 0; bit < 4096; ++bit) {
        uint64_t carry = 0;
        for (size_t i = 0; i < 64; ++i) { uint64_t v = (uint64_t(rr[i]) << 1) | carry; rr[i] = uint32_t(v); carry = v >> 32; }
        bool greater = carry;
        if (!greater) for (int i = 63; i >= 0; --i) { if (rr[i] != n[i]) { greater = rr[i] > n[i]; break; } if (i == 0) greater = true; }
        if (greater) { uint64_t borrow = 0; for (size_t i = 0; i < 64; ++i) { uint64_t sub = uint64_t(n[i]) + borrow; uint64_t value = rr[i]; rr[i] = uint32_t(value - sub); borrow = value < sub; } }
    }
    Bytes packet;
    auto word = [&](uint32_t v) { for (int i = 0; i < 4; ++i) packet.push_back((v >> (i * 8)) & 255); };
    word(64); word(0 - inverse); for (auto x : n) word(x); for (auto x : rr) word(x);
    uint32_t e = 0; for (auto x : exponent) e = (e << 8) | x; word(e);
    return base64(packet) + " voboost@localhost\n";
}
}

std::string vab_public_key(SecKeyRef key) { return adb_public(key); }
bool vab_write_public_key(const std::string& directory, const std::string& public_key) {
    return atomic_write(directory + "/adbkey.pub", public_key);
}

bool vab_prepare_keys(const std::string& directory) {
    if (directory.empty() || directory.size() > PATH_MAX - 32) return false;
    struct stat st{};
    if (lstat(directory.c_str(), &st) != 0) {
        if (errno != ENOENT || (mkdir(directory.c_str(), 0700) != 0 && errno != EEXIST)) return false;
        if (lstat(directory.c_str(), &st) != 0) return false;
    }
    if (!S_ISDIR(st.st_mode) || st.st_uid != getuid()) return false;
    std::string path = directory + "/adbkey";
    if (lstat(path.c_str(), &st) == 0) return secure_existing_private(path);
    if (errno != ENOENT) return false;
    int bits = 2048;
    CFNumberRef size = CFNumberCreate(nullptr, kCFNumberIntType, &bits);
    const void* keys[] = {kSecAttrKeyType, kSecAttrKeySizeInBits, kSecAttrIsPermanent};
    const void* values[] = {kSecAttrKeyTypeRSA, size, kCFBooleanFalse};
    CFDictionaryRef attrs = CFDictionaryCreate(nullptr, keys, values, 3, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFErrorRef error = nullptr;
    SecKeyRef key = SecKeyCreateRandomKey(attrs, &error);
    CFRelease(attrs); CFRelease(size); if (error) CFRelease(error);
    if (!key) return false;
    error = nullptr;
    CFDataRef data = SecKeyCopyExternalRepresentation(key, &error);
    if (error) CFRelease(error);
    std::string pub = adb_public(key); CFRelease(key);
    if (!data || pub.empty()) { if (data) CFRelease(data); return false; }
    Bytes der(CFDataGetBytePtr(data), CFDataGetBytePtr(data) + CFDataGetLength(data)); CFRelease(data);
    std::string encoded = base64(der), pem = "-----BEGIN RSA PRIVATE KEY-----\n";
    for (size_t i = 0; i < encoded.size(); i += 64) pem += encoded.substr(i, 64) + "\n";
    pem += "-----END RSA PRIVATE KEY-----\n";
    // Do not overwrite another process's key. If it won the race, import it on caller's next attempt.
    bool ok = atomic_write(path, pem);
    if (ok) return atomic_write(path + ".pub", pub);
    // A concurrent creator may have won. Reuse it; configure derives its public key.
    return secure_existing_private(path);
}
