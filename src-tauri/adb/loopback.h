#ifndef VOBOOST_ADB_LOOPBACK_H
#define VOBOOST_ADB_LOOPBACK_H

#include <atomic>
#include <cstdint>
#include <memory>
#include <string>

struct BlockingConnection;
struct Connection;

// Numeric IPv4 loopback only; console_port is validated by the closed host ABI.
std::unique_ptr<BlockingConnection> vab_connect_emulator(uint32_t console_port,
                                                       const std::atomic<bool>& stopping);
void vab_register_emulator(std::shared_ptr<Connection> connection, const std::string& serial);

#endif

