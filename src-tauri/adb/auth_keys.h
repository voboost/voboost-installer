#pragma once
#include <string>
// Creates a private SDK-compatible RSA key only when absent; never replaces one.
// Reconstructs a missing .pub from the private key. All files remain mode 0600.
bool vab_prepare_keys(const std::string& directory);
#include <Security/Security.h>
std::string vab_public_key(SecKeyRef key);
bool vab_write_public_key(const std::string& directory, const std::string& public_key);
