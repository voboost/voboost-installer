#include "voboost_adb_api.h"
#include "adb_auth.h"
#include "transport.h"
#include <android-base/logging.h>
#include <cassert>
#include <string>
#include <vector>

struct Entry { int severity; std::string file; unsigned line; std::string text; };
static std::vector<Entry> entries;
static void capture(int32_t severity, const char* file, uint32_t line, const char* message) {
    entries.push_back({severity, file ? file : "", line, message ? message : ""});
}
extern int vab_auth_configure(const std::string&);
extern void vab_auth_clear();

static void expect_auth_warning(const std::string& message) {
    assert(!entries.empty());
    const auto& entry = entries.back();
    assert(entry.severity == android::base::WARNING);
    assert(entry.file.ends_with("auth_security.cpp") && entry.line > 0);
    assert(entry.text == message);
}

int main(int argc, char** argv) {
    assert(argc == 2); // An owned temporary directory for generated test keys.
    // No USB initialization: exercise the same AOSP logger used by transport.
    vab_set_log_callback(capture);
    LOG(INFO) << "transport information";
    LOG(WARNING) << "transport warning";
    LOG(ERROR) << "transport failure";
    assert(entries.size() == 3);
    assert(entries[0].severity == 2 && entries[0].text == "transport information");
    assert(entries[1].severity == 3 && entries[1].text == "transport warning");
    assert(entries[2].severity == 4 && entries[2].text == "transport failure");
    for (const auto& entry : entries) {
        assert(entry.file.ends_with("logging.cpp") && entry.line > 0);
    }

    // Exercise the real auth producers and native callback without USB or a peer.
    vab_auth_clear();
    {
        atransport transport(kTransportUsb, nullptr, kCsAuthorizing);
        send_auth_response("", 0, &transport);
        expect_auth_warning("Failed to get user public key");
    }
    assert(vab_auth_configure(argv[1]) == 0);
    {
        atransport transport(kTransportUsb, nullptr, kCsAuthorizing);
        send_auth_response("", 0, &transport);
        expect_auth_warning("Error signing the token");
    }
    vab_auth_clear();
}
