/* Experimental ABI v1 for standalone host proof; not a production API guarantee. */
#ifndef VOBOOST_ADB_API_DRAFT_H
#define VOBOOST_ADB_API_DRAFT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct VabHost VabHost;
typedef uint64_t VabOperationId;

typedef struct {
    const uint8_t* data;
    size_t size;
} VabBytes;

enum {
    VAB_OK = 0,
    VAB_INVALID = -1,
    VAB_UNSUPPORTED = -2,
    VAB_OFFLINE = -3,
    VAB_UNAUTHORIZED = -4,
    VAB_BUSY = -5,
    VAB_TIMEOUT = -6,
    VAB_CANCELLED = -7,
    VAB_PROTOCOL_ERROR = -8,
    VAB_IO_ERROR = -9,
    VAB_TRUNCATED = -10,
    VAB_WOULD_BLOCK = -11,
    VAB_STALE_DEVICE = -12
};

enum {
    VAB_SERVICE_SHELL_V2_RAW = 1,
    VAB_SERVICE_ROOT = 2,
    VAB_SERVICE_REMOUNT = 3,
    VAB_SERVICE_REBOOT = 4
};

enum {
    VAB_EVENT_HOST_READY = 1,
    VAB_EVENT_DEVICE = 2,
    VAB_EVENT_OPENED = 3,
    VAB_EVENT_STDOUT = 4,
    VAB_EVENT_STDERR = 5,
    VAB_EVENT_TERMINAL = 6
};

typedef struct {
    uint32_t struct_size;
    uint32_t abi_version;
    /* Copied by create; explicit key directory policy replaces mutable env. */
    VabBytes key_directory;
    uint64_t maximum_queued_input_bytes;
    uint64_t maximum_queued_output_bytes;
    /* 1 starts the native IOKit USB scan; 0 disables USB for emulator attachment or injected test Connections. */
    uint32_t native_usb;
} VabHostConfig;

/* DEVICE state UINT32_MAX means this serial/generation was removed.
 * Remaining DEVICE states are upstream ConnectionState values 0..11. */
#define VAB_DEVICE_REMOVED UINT32_MAX

typedef struct {
    uint32_t struct_size;
    uint32_t type;
    VabOperationId operation;
    uint64_t device_generation;
    int32_t status;
    int32_t remote_exit_code;
    uint32_t has_remote_exit_code;
    uint32_t device_state;
    VabBytes serial;
    VabBytes model;
    VabBytes product;
    VabBytes payload;
    /* All views remain valid until release; release uses the library allocator. */
    void* private_event;
} VabEvent;

/* Register once before host creation. Strings are borrowed for this call only;
 * severity is android-base VERBOSE=0 through FATAL=6. The callback must not
 * unwind or call back into ADB. It may run concurrently on transport threads. */
typedef void (*VabLogCallback)(int32_t severity, const char* file, uint32_t line,
                               const char* message);
void vab_set_log_callback(VabLogCallback callback);

/* Proof lifetime: one host create attempt per process; no restart after shutdown. */
int32_t vab_host_create(const VabHostConfig* config, VabHost** out_host);
int32_t vab_host_scan(VabHost* host);
/* Retain one immutable emulator target with USB disabled. Only canonical even
 * console ports 1024..65534 are accepted; raw ADB is numeric 127.0.0.1:(N+1).
 * Repeating the same target is idempotent; replacing it is INVALID. Attachment
 * and bounded reconnect are asynchronous and emit the ordinary DEVICE events.
 * No hostname, arbitrary port, scanner, server, or fallback is exposed.
 */
int32_t vab_host_attach_emulator(VabHost* host, uint32_t console_port);

/* Inputs are copied. generation prevents stale operations after transport reconnect.
 * SHELL_V2_RAW accepts command bytes and reports shell exit status.
 * ROOT/REMOUNT/REBOOT require empty command and open exactly root:/remount:/reboot:.
 * Their raw response is STDOUT, never shell framing; terminal has no exit code.
 * OK means the accepted stream ended, NOT successful root/remount/reboot: callers
 * must inspect service output and independently reconnect/verify target state.
 * EOF before OPENED is PROTOCOL_ERROR. Read errors are IO_ERROR. Accepted
 * ROOT/REBOOT EOF permits expected daemon restart/disconnect; REMOUNT requires
 * a clean stream close while transport is online, otherwise IO_ERROR. No arbitrary service names or reboot modes are exposed.
 * write/close_stdin are UNSUPPORTED for control services.
 * Event/operation admission is bounded; a stalled consumer eventually gets BUSY.
 * Completed operations are reclaimed; later calls with retired IDs are INVALID.
 */
int32_t vab_open(VabHost* host, VabBytes serial, uint64_t generation,
                 uint32_t service, VabBytes command, uint64_t timeout_ms,
                 VabOperationId* out_operation);
int32_t vab_write(VabHost* host, VabOperationId operation, VabBytes bytes,
                  size_t* accepted_bytes);
int32_t vab_close_stdin(VabHost* host, VabOperationId operation);
/* Closes one stream; never kicks unrelated streams on the transport. */
int32_t vab_cancel(VabHost* host, VabOperationId operation);

/* One event consumer; timeout bounds waiting and does not cancel operations. */
int32_t vab_next_event(VabHost* host, uint64_t wait_timeout_ms, VabEvent* out_event);
void vab_event_release(VabEvent* event);

/* Bounded wait; VAB_TIMEOUT leaves cleanup running. Call shutdown again before destroy. */
int32_t vab_host_shutdown(VabHost* host, uint64_t timeout_ms);
/* Requires successful shutdown and release of every outstanding event. */
void vab_host_destroy(VabHost* host);

#ifdef __cplusplus
}
#endif

#endif

