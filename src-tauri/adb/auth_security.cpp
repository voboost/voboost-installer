/*
 * Copyright (C) 2012 The Android Open Source Project
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

// Scoped legacy auth adapter. RSA signing and AUTH flow below retain upstream copyright.
#include "adb_auth.h"
#include "transport.h"
#include "auth_keys.h"
#include <fcntl.h>
#include <unistd.h>
#include <sys/stat.h>
#include <Security/Security.h>
#include <CoreFoundation/CoreFoundation.h>
#include <fstream>
#include <iterator>
#include <vector>
struct rsa_st {
    SecKeyRef key;
    explicit rsa_st(SecKeyRef value) : key(value) {}
    ~rsa_st() { CFRelease(key); }
};
static std::shared_ptr<RSA> g_key;
static std::string g_public_key;
static std::vector<uint8_t> decode_private_pem(const std::string& pem) {
    bool pkcs8 = pem.find("-----BEGIN PRIVATE KEY-----") != std::string::npos;
    const std::string begin = pkcs8 ? "-----BEGIN PRIVATE KEY-----" : "-----BEGIN RSA PRIVATE KEY-----";
    const std::string end = pkcs8 ? "-----END PRIVATE KEY-----" : "-----END RSA PRIVATE KEY-----";
    auto first = pem.find(begin), last = pem.find(end);
    if (first == std::string::npos || last == std::string::npos || last <= first) return {};
    first += begin.size();
    std::vector<uint8_t> der;
    unsigned bits = 0, value = 0;
    bool padding = false;
    for (size_t i = first; i < last; ++i) {
        unsigned char c = pem[i];
        if (c == ' ' || c == '\r' || c == '\n' || c == '\t') continue;
        if (c == '=') { padding = true; continue; }
        if (padding) return {};
        unsigned n;
        if (c >= 'A' && c <= 'Z') n = c - 'A';
        else if (c >= 'a' && c <= 'z') n = c - 'a' + 26;
        else if (c >= '0' && c <= '9') n = c - '0' + 52;
        else if (c == '+') n = 62;
        else if (c == '/') n = 63;
        else return {};
        value = (value << 6) | n; bits += 6;
        if (bits >= 8) { bits -= 8; der.push_back((value >> bits) & 255); }
    }
    if (!pkcs8) return der;
    // PKCS#8 PrivateKeyInfo: version 0, rsaEncryption + NULL, private PKCS#1 OCTET STRING.
    auto element = [](const std::vector<uint8_t>& input, size_t& pos, uint8_t tag, std::vector<uint8_t>& out) {
        if (pos + 2 > input.size() || input[pos++] != tag) return false;
        size_t count = input[pos++];
        if (count & 128) {
            size_t bytes = count & 127; count = 0;
            if (!bytes || bytes > sizeof(size_t) || bytes > input.size() - pos || input[pos] == 0) return false;
            while (bytes--) count = (count << 8) | input[pos++];
            if (count < 128) return false;
        }
        if (count > input.size() - pos) return false;
        out.assign(input.begin() + pos, input.begin() + pos + count); pos += count;
        return true;
    };
    std::vector<uint8_t> sequence, version, algorithm, key;
    size_t pos = 0;
    if (!element(der, pos, 0x30, sequence) || pos != der.size()) return {};
    pos = 0;
    if (!element(sequence, pos, 0x02, version) || version != std::vector<uint8_t>{0} ||
        !element(sequence, pos, 0x30, algorithm) || !element(sequence, pos, 0x04, key) || pos != sequence.size()) return {};
    const std::vector<uint8_t> rsa_algorithm = {0x06,0x09,0x2a,0x86,0x48,0x86,0xf7,0x0d,0x01,0x01,0x01};
    if (algorithm != rsa_algorithm && algorithm != std::vector<uint8_t>{0x06,0x09,0x2a,0x86,0x48,0x86,0xf7,0x0d,0x01,0x01,0x01,0x05,0x00}) return {};
    return key;
}
int vab_auth_configure(const std::string& directory) {
    g_key.reset(); g_public_key.clear();
    if (directory.empty()) return 0;
    if (!vab_prepare_keys(directory)) return -1;
    int fd = open((directory + "/adbkey").c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0) return -1;
    struct stat st{};
    if (fstat(fd, &st) || !S_ISREG(st.st_mode) || st.st_uid != getuid() || st.st_nlink != 1 || (st.st_mode & 0777) != 0600 || st.st_size <= 0 || st.st_size > 16384) { close(fd); return -1; }
    std::string pem(static_cast<size_t>(st.st_size), '\0');
    size_t pos = 0;
    while (pos < pem.size()) { ssize_t n = read(fd, pem.data() + pos, pem.size() - pos); if (n < 0 && errno == EINTR) continue; if (n <= 0) { close(fd); return -1; } pos += n; }
    close(fd);
    auto der = decode_private_pem(pem);
    if (der.empty()) return -1;
    CFDataRef data = CFDataCreate(nullptr, der.data(), der.size());
    int bits = 2048;
    CFNumberRef size = CFNumberCreate(nullptr, kCFNumberIntType, &bits);
    const void* keys[] = {kSecAttrKeyType, kSecAttrKeyClass, kSecAttrKeySizeInBits};
    const void* values[] = {kSecAttrKeyTypeRSA, kSecAttrKeyClassPrivate, size};
    CFDictionaryRef attrs = CFDictionaryCreate(nullptr, keys, values, 3,
        &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFErrorRef error = nullptr;
    SecKeyRef key = SecKeyCreateWithData(data, attrs, &error);
    CFRelease(attrs); CFRelease(size); CFRelease(data);
    if (error) CFRelease(error);
    if (!key) return -1;
    if (SecKeyGetBlockSize(key) != 256 ||
        !SecKeyIsAlgorithmSupported(key, kSecKeyOperationTypeSign,
          kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA1)) { CFRelease(key); return -1; }
    std::string public_key;
    int public_fd = open((directory + "/adbkey.pub").c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
    bool missing_public = public_fd < 0 && errno == ENOENT;
    if (public_fd >= 0) {
        struct stat public_stat{};
        if (fstat(public_fd, &public_stat) || !S_ISREG(public_stat.st_mode) ||
            public_stat.st_uid != getuid() || public_stat.st_size <= 0 || public_stat.st_size >= MAX_PAYLOAD_V1) {
            close(public_fd); CFRelease(key); return -1;
        }
        public_key.resize(static_cast<size_t>(public_stat.st_size));
        size_t read_pos = 0;
        while (read_pos < public_key.size()) {
            ssize_t count = read(public_fd, public_key.data() + read_pos, public_key.size() - read_pos);
            if (count < 0 && errno == EINTR) continue;
            if (count <= 0) { close(public_fd); CFRelease(key); return -1; }
            read_pos += count;
        }
        close(public_fd);
    } else if (!missing_public) { CFRelease(key); return -1; }
    while (!public_key.empty() && (public_key.back() == '\n' || public_key.back() == '\r')) public_key.pop_back();
    std::string derived = vab_public_key(key);
    if (derived.empty()) { CFRelease(key); return -1; }
    if (missing_public) {
        if (!vab_write_public_key(directory, derived)) { CFRelease(key); return -1; }
        public_key = derived;
        while (!public_key.empty() && (public_key.back() == '\n' || public_key.back() == '\r')) public_key.pop_back();
    }
    auto data_part = [](const std::string& value) { return value.substr(0, value.find_first_of(" \t\r\n")); };
    if (public_key.size() >= MAX_PAYLOAD_V1 || data_part(public_key) != data_part(derived)) { CFRelease(key); return -1; }
    g_key = std::make_shared<RSA>(key); g_public_key = std::move(public_key);
    return 0;
}
void vab_auth_clear() { g_key.reset(); g_public_key.clear(); }
std::deque<std::shared_ptr<RSA>> adb_auth_get_private_keys() {
    std::deque<std::shared_ptr<RSA>> result;
    if (g_key) result.push_back(g_key);
    result.push_back(nullptr);
    return result;
}
std::string adb_auth_get_userkey() { return g_public_key; }
static std::string adb_auth_sign(RSA* key, const char* token, size_t token_size) {
    if (!key || token_size != TOKEN_SIZE) return {};
    CFDataRef digest = CFDataCreate(nullptr, reinterpret_cast<const UInt8*>(token), token_size);
    CFErrorRef error = nullptr;
    CFDataRef signature = SecKeyCreateSignature(key->key,
        kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA1, digest, &error);
    CFRelease(digest);
    if (error) CFRelease(error);
    if (!signature) return {};
    std::string result(reinterpret_cast<const char*>(CFDataGetBytePtr(signature)), CFDataGetLength(signature));
    CFRelease(signature);
    return result;
}

static void send_auth_publickey(atransport* t) {
    VLOG(AUTH) << "Calling send_auth_publickey";

    std::string key = adb_auth_get_userkey();
    if (key.empty()) {
        LOG(WARNING) << "Failed to get user public key";
        return;
    }

    if (key.size() >= MAX_PAYLOAD_V1) {
        LOG(WARNING) << "User public key too large " << key.size() << " bytes";
        return;
    }

    apacket* p = get_apacket();
    p->msg.command = A_AUTH;
    p->msg.arg0 = ADB_AUTH_RSAPUBLICKEY;

    // adbd expects a null-terminated string.
    p->payload.assign(key.data(), key.data() + key.size() + 1);
    p->msg.data_length = p->payload.size();
    send_packet(p, t);
}

void send_auth_response(const char* token, size_t token_size, atransport* t) {
    std::shared_ptr<RSA> key = t->NextKey();
    if (key == nullptr) {
        // No more private keys to try, send the public key.
        t->SetConnectionState(kCsUnauthorized);
        t->SetConnectionEstablished(true);
        send_auth_publickey(t);
        return;
    }

    VLOG(AUTH) << "Calling send_auth_response";
    apacket* p = get_apacket();

    std::string result = adb_auth_sign(key.get(), token, token_size);
    if (result.empty()) {
        LOG(WARNING) << "Error signing the token";
        put_apacket(p);
        return;
    }

    p->msg.command = A_AUTH;
    p->msg.arg0 = ADB_AUTH_SIGNATURE;
    p->payload.assign(result.begin(), result.end());
    p->msg.data_length = p->payload.size();
    send_packet(p, t);
}

