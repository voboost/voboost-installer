#include "sysdeps.h"
#include "voboost_adb_api.h"
#include "loopback.h"
#include "transport.h"
#include "client/usb.h"
#include "shell_protocol.h"
#include <android-base/logging.h>
#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <deque>
#include <future>
#include <map>
#include <thread>
#include <mutex>
#include <vector>
#include <chrono>
using namespace std::chrono_literals;
int adb_trace_mask = 0;
extern int vab_auth_configure(const std::string&);
extern void vab_auth_clear();
extern void vab_fdevent_dispose();
struct Operation;
struct EventStorage {
    VabEvent event{};
    std::string serial, model, product;
    std::vector<uint8_t> bytes;
    size_t accounted=0;
    bool reserved_removal=false;
};
struct VabHost {
    std::mutex mutex;
    std::condition_variable events_cv;
    std::deque<std::unique_ptr<EventStorage>> events;
    std::map<uint64_t,std::shared_ptr<Operation>> operations;
    std::thread worker,watchdog,shutdown_worker,connector;
    std::mutex connector_mutex;
    std::condition_variable connector_cv;
    std::atomic<uint32_t> emulator_console_port{0};
    std::mutex shutdown_mutex;
    std::condition_variable shutdown_cv;
    bool cleanup_started=false,cleanup_complete=false;
    std::atomic<bool> stopping{false},stopped{false};
    std::atomic<size_t> outstanding{0};
    size_t queued_output=0,queued_removals=0,removal_events=0,max_input=262144,max_output=4194304;
    std::atomic<bool> retry_devices{false};
    uint64_t next_id=1;
    bool native_usb=false;
};
struct Operation {
    VabHost* host;
    uint64_t id,generation;
    unique_fd fd;
    unsigned local_id=0;
    std::atomic<bool> opened{false},done{false},finished{false},launched{false},closed_online{false};
    uint32_t service=VAB_SERVICE_SHELL_V2_RAW;
    std::chrono::steady_clock::time_point deadline;
    // Publish all input_cv predicate changes under input_mutex, including done.
    std::mutex input_mutex;
    std::condition_variable input_cv;
    int requested_status=0;
    std::deque<std::vector<uint8_t>> input;
    size_t queued_input=0;
    bool close_stdin=false;
    std::thread reader,writer;
    void (*original_ready)(asocket*)=nullptr;
    void (*original_close)(asocket*)=nullptr;
};
static std::atomic<VabHost*> active_host{nullptr};
static std::atomic<bool> ever_created{false};
static std::map<uint64_t,std::string> known_devices; // looper only
static std::map<unsigned,std::weak_ptr<Operation>> socket_operations; // looper only
static std::string copy_bytes(VabBytes b) { return b.size ? std::string(reinterpret_cast<const char*>(b.data),b.size) : std::string(); }
static bool valid_bytes(VabBytes b,size_t max) { return (!b.size || b.data) && b.size <= max; }
static void sync_loop(std::function<void()> fn) {
    auto promise=std::make_shared<std::promise<void>>(); auto future=promise->get_future();
    fdevent_run_on_looper([fn=std::move(fn),promise](){fn();promise->set_value();}); future.get();
}
static void release_event_budget(VabHost* h,const EventStorage* e) {
    if(e->reserved_removal) {h->queued_removals-=e->accounted;--h->removal_events;}
    else h->queued_output-=e->accounted;
}
static bool emit(VabHost* h,std::unique_ptr<EventStorage> e) {
    size_t cost=0;
    for(size_t size:{e->bytes.size(),e->serial.size(),e->model.size(),e->product.size()}) {
        if(size>SIZE_MAX-cost)return false;
        cost+=size;
    }
    const bool removed=e->event.type==VAB_EVENT_DEVICE&&e->event.device_state==VAB_DEVICE_REMOVED;
    std::lock_guard lock(h->mutex);
    // Refund a same-serial replacement for admission, but retain the truthful old
    // state until the replacement has actually been admitted.
    size_t refund_output=0,refund_removals=0,refund_count=0,refund_removal_count=0;
    const auto replaces=[&](const auto& old) {return e->event.type==VAB_EVENT_DEVICE&&old->event.type==VAB_EVENT_DEVICE&&old->serial==e->serial;};
    for(const auto& old:h->events)if(replaces(old)) {
        ++refund_count;
        if(old->reserved_removal){refund_removals+=old->accounted;++refund_removal_count;}
        else refund_output+=old->accounted;
    }
    const auto output=h->queued_output-refund_output;
    const auto removals=h->queued_removals-refund_removals;
    const auto removal_count=h->removal_events-refund_removal_count;
    if(removed) {
        // Charged control reserve remains deliverable when ordinary output is full.
        if(cost>1024||removal_count>=4096||cost>4194304-removals)return false;
    } else if(h->events.size()-refund_count-removal_count>=4096||cost>h->max_output-output)return false;
    for(auto it=h->events.begin();it!=h->events.end();) {
        if(replaces(*it)){release_event_budget(h,it->get());it=h->events.erase(it);}else ++it;
    }
    if(removed){h->queued_removals+=cost;++h->removal_events;e->reserved_removal=true;}
    else h->queued_output+=cost;
    e->accounted=cost;h->events.push_back(std::move(e));h->events_cv.notify_one();return true;
}
static std::unique_ptr<EventStorage> event(uint32_t type,Operation* op=nullptr) {
    auto e=std::make_unique<EventStorage>();e->event.struct_size=sizeof(VabEvent);e->event.type=type;
    if (op) {e->event.operation=op->id;e->event.device_generation=op->generation;}return e;
}
static bool selected_transport(VabHost* h, const atransport* t) {
    const auto port = h->emulator_console_port.load();
    return port ? t->type == kTransportLocal && t->serial == "emulator-" + std::to_string(port)
                : t->type == kTransportUsb;
}
void vab_transport_changed() {
    auto* h=active_host.load();if(!h||h->stopping)return;
    std::map<uint64_t,std::string> current,next_known;
    std::vector<const atransport*> selected;
    std::vector<uint64_t> kicks;
    iterate_transports([&](const atransport* t) {
        if(!selected_transport(h,t))return true;
        if(t->serial.empty()||t->serial.size()>1024||selected.size()>=4096) {kicks.push_back(t->id);return true;}
        current[t->id]=t->serial;selected.push_back(t);return true;
    });
    // Old removals precede new online states for the same serial.
    for(const auto& [generation,serial]:known_devices) {
        if(current.count(generation)) {next_known[generation]=serial;continue;}
        auto e=event(VAB_EVENT_DEVICE);e->event.device_generation=generation;e->event.device_state=VAB_DEVICE_REMOVED;e->serial=serial;
        if(!emit(h,std::move(e))) {next_known[generation]=serial;h->retry_devices=true;}
    }
    for(const auto* t:selected) {
        if(!next_known.count(t->id)&&next_known.size()>=4096) {kicks.push_back(t->id);continue;}
        auto e=event(VAB_EVENT_DEVICE);e->event.device_generation=t->id;e->event.device_state=t->GetConnectionState();
        e->serial=t->serial;e->model=t->model;e->product=t->product;
        if(emit(h,std::move(e)))next_known[t->id]=t->serial;else kicks.push_back(t->id);
    }
    known_devices=std::move(next_known);
    // Defer stopping until iteration is complete; retain IDs, never raw pointers.
    for(auto id:kicks)fdevent_run_on_looper([id]() {
        atransport* selected=nullptr;
        iterate_transports([&](const atransport* t) {if(t->id==id)selected=const_cast<atransport*>(t);return true;});
        if(selected)selected->Kick();
    });
}
void adb_notify_device_scan_complete() {}
void update_transport_status() {}
void adb_wait_for_device_initialization() {}
static std::shared_ptr<Operation> find_operation(VabHost* h,uint64_t id) {
    if (!h) return {};std::lock_guard lock(h->mutex);auto it=h->operations.find(id);return it==h->operations.end()?nullptr:it->second;
}
static void close_core(const std::shared_ptr<Operation>& op) {
    if (!op->local_id) return;
    auto* s=find_local_socket(op->local_id,0);
    if (s) { s->packet_queue.clear();s->close(s); }
    op->local_id=0;
}
static void request_stop(const std::shared_ptr<Operation>& op,int status) {
    {
        std::lock_guard lock(op->input_mutex);
        if (op->done) return;
        if (!op->requested_status) op->requested_status = status;
    }
    adb_shutdown(op->fd.get());
    op->input_cv.notify_all();
}
void vab_socket_overflow(asocket* s) {
    auto it=socket_operations.find(s->id);
    auto op=it==socket_operations.end()?nullptr:it->second.lock();
    if(op)request_stop(op,VAB_TRUNCATED);
}
static void ready_hook(asocket* s) {
    auto it=socket_operations.find(s->id);auto op=it==socket_operations.end()?nullptr:it->second.lock();
    if (!op) return;
    if (!op->opened.exchange(true)) emit(op->host,event(VAB_EVENT_OPENED,op.get()));
    op->original_ready(s);
}
static void close_hook(asocket* s) {
    auto it=socket_operations.find(s->id);auto op=it==socket_operations.end()?nullptr:it->second.lock();
    socket_operations.erase(s->id);
    if (op) { op->closed_online=s->transport&&s->transport->online;op->local_id=0;s->ready=op->original_ready;s->close=op->original_close;s->close(s); }
}
static void writer_main(const std::shared_ptr<Operation>& op) {
    auto codec=std::make_unique<ShellProtocol>(op->fd.get());
    for (;;) {
        std::vector<uint8_t> bytes;bool close=false;
        {std::unique_lock lock(op->input_mutex);op->input_cv.wait(lock,[&](){return op->done || op->requested_status || !op->input.empty() || op->close_stdin;});
         if(op->done || op->requested_status) return;
         if(!op->input.empty()){bytes=std::move(op->input.front());op->input.pop_front();op->queued_input-=bytes.size();}
         else close=op->close_stdin;}
        if(close) {codec->Write(ShellProtocol::kIdCloseStdin,0);return;}
        for(size_t offset=0;offset<bytes.size();) {
            size_t n=std::min(bytes.size()-offset,codec->data_capacity());memcpy(codec->data(),bytes.data()+offset,n);
            if(!codec->Write(ShellProtocol::kIdStdin,n)) return;offset+=n;
        }
    }
}
static void reader_main(const std::shared_ptr<Operation>& op) {
    auto codec=std::make_unique<ShellProtocol>(op->fd.get());
    bool has_exit=false;int exit_code=0,status=VAB_PROTOCOL_ERROR;
    if(op->service!=VAB_SERVICE_SHELL_V2_RAW) {
        uint8_t buffer[4096];
        for(;;) {
            auto n=adb_read(op->fd.get(),buffer,sizeof(buffer));
            if(n<0&&errno==EINTR)continue;
            if(n<0){status=VAB_IO_ERROR;break;}
            if(n==0){status=!op->opened?VAB_PROTOCOL_ERROR:(op->service==VAB_SERVICE_REMOUNT&&!op->closed_online?VAB_IO_ERROR:VAB_OK);break;}
            auto e=event(VAB_EVENT_STDOUT,op.get());e->bytes.assign(buffer,buffer+n);
            if(!emit(op->host,std::move(e))){status=VAB_TRUNCATED;break;}
        }
    } else {
    while(codec->Read()) {
        int id=codec->id();size_t n=codec->data_length();
        if(id==ShellProtocol::kIdExit) {
            if(n!=1) break;
            has_exit=true;exit_code=static_cast<uint8_t>(codec->data()[0]);status=VAB_OK;break;
        }
        if(id!=ShellProtocol::kIdStdout && id!=ShellProtocol::kIdStderr) break;
        auto e=event(id==ShellProtocol::kIdStdout?VAB_EVENT_STDOUT:VAB_EVENT_STDERR,op.get());
        e->bytes.assign(codec->data(),codec->data()+n);
        if(!emit(op->host,std::move(e))) {status=VAB_TRUNCATED;break;}
    }
    }
    {
        std::lock_guard lock(op->input_mutex);
        if (op->requested_status) status = op->requested_status;
        op->done = true;
    }
    adb_shutdown(op->fd.get());
    op->input_cv.notify_all();
    if(op->writer.joinable())op->writer.join();
    sync_loop([&](){close_core(op);});
    auto e=event(VAB_EVENT_TERMINAL,op.get());e->event.status=status;e->event.remote_exit_code=exit_code;e->event.has_remote_exit_code=has_exit;
    // A terminal event must remain deliverable even when the byte budget is exhausted.
    {std::lock_guard lock(op->host->mutex);op->host->events.push_back(std::move(e));op->host->events_cv.notify_one();}
    op->finished=true;
}
extern "C" void vab_set_log_callback(VabLogCallback callback) {
    android::base::SetLogger([callback](android::base::LogId, android::base::LogSeverity severity,
            const char*, const char* file, unsigned int line, const char* message) {
        if(callback) callback(static_cast<int32_t>(severity),file,line,message);
    });
}
extern "C" int32_t vab_host_create(const VabHostConfig* cfg,VabHost** out) {
    if(!cfg||!out||cfg->struct_size!=sizeof(*cfg)||cfg->abi_version!=1||!valid_bytes(cfg->key_directory,4096)||cfg->native_usb>1||cfg->maximum_queued_input_bytes>16*1024*1024||cfg->maximum_queued_output_bytes>64*1024*1024||copy_bytes(cfg->key_directory).find('\0')!=std::string::npos)return VAB_INVALID;
    *out=nullptr;
    if(ever_created.exchange(true))return VAB_BUSY;
    if(vab_auth_configure(copy_bytes(cfg->key_directory))!=0)return VAB_UNAUTHORIZED;
    auto* h=new VabHost();h->native_usb=cfg->native_usb;
    if(cfg->maximum_queued_input_bytes)h->max_input=cfg->maximum_queued_input_bytes;
    if(cfg->maximum_queued_output_bytes)h->max_output=cfg->maximum_queued_output_bytes;
    active_host=h;
    h->worker=std::thread([h](){if(h->native_usb)usb_init();emit(h,event(VAB_EVENT_HOST_READY));fdevent_loop();vab_fdevent_dispose();h->stopped=true;h->events_cv.notify_all();});
    h->watchdog=std::thread([h](){while(!h->stopping){
        std::vector<std::shared_ptr<Operation>> ops;{std::lock_guard lock(h->mutex);for(auto& [id,op]:h->operations)ops.push_back(op);}
        for(auto& op:ops) {
            if(!op->done&&std::chrono::steady_clock::now()>=op->deadline)request_stop(op,VAB_TIMEOUT);
            if(op->finished&&op->launched) {
                // Reap on the watchdog, never on the stream's own reader thread.
                if(op->reader.joinable())op->reader.join();
                std::lock_guard lock(h->mutex);h->operations.erase(op->id);
            }
        }
        std::this_thread::sleep_for(10ms);
    }});
    *out=h;return VAB_OK;
}
static void emulator_main(VabHost* h) {
    const auto port = h->emulator_console_port.load();
    const auto serial = "emulator-" + std::to_string(port);
    while (!h->stopping.load()) {
        bool attached = false;
        sync_loop([&]() {
            iterate_transports([&](const atransport* t) {
                if (selected_transport(h,t)) attached = true;
                return true;
            });
        });
        if (!attached && !h->stopping.load()) {
            auto connection = vab_connect_emulator(port, h->stopping);
            if (connection && !h->stopping.load()) {
                auto adapter = std::make_shared<BlockingConnectionAdapter>(std::move(connection));
                sync_loop([&]() {
                    if (!h->stopping.load()) vab_register_emulator(adapter, serial);
                });
            }
        }
        std::unique_lock lock(h->connector_mutex);
        h->connector_cv.wait_for(lock, 250ms, [&]() { return h->stopping.load(); });
    }
}
extern "C" int32_t vab_host_attach_emulator(VabHost* h, uint32_t console_port) {
    if (!h || console_port < 1024 || console_port > 65534 || console_port % 2) return VAB_INVALID;
    std::lock_guard lock(h->shutdown_mutex);
    if (h->stopping || h->native_usb) return VAB_INVALID;
    const auto selected = h->emulator_console_port.load();
    if (selected) return selected == console_port ? VAB_OK : VAB_INVALID;
    h->emulator_console_port = console_port;
    h->connector = std::thread(emulator_main,h);
    return VAB_OK;
}
extern "C" int32_t vab_host_scan(VabHost* h) {if(!h||h->stopping)return VAB_INVALID;sync_loop([](){vab_transport_changed();});return VAB_OK;}
extern "C" int32_t vab_open(VabHost* h,VabBytes serial,uint64_t generation,uint32_t service,VabBytes command,uint64_t timeout,VabOperationId* out) {
    if(!h||h->stopping||!out||!valid_bytes(serial,1024)||!serial.size||!valid_bytes(command,4096)||!timeout||timeout>3600000)return VAB_INVALID;
    if(service<VAB_SERVICE_SHELL_V2_RAW||service>VAB_SERVICE_REBOOT)return VAB_UNSUPPORTED;
    if(service!=VAB_SERVICE_SHELL_V2_RAW&&command.size)return VAB_INVALID;
    auto serial_s=copy_bytes(serial),command_s=copy_bytes(command);
    if(serial_s.find('\0')!=std::string::npos||command_s.find('\0')!=std::string::npos)return VAB_INVALID;
    auto op=std::make_shared<Operation>();op->host=h;op->generation=generation;op->service=service;op->deadline=std::chrono::steady_clock::now()+std::chrono::milliseconds(timeout);
    {std::lock_guard lock(h->mutex);if(h->operations.size()>=128||h->events.size()+h->operations.size()>=4096)return VAB_BUSY;op->id=h->next_id++;}
    int result=VAB_OFFLINE;
    sync_loop([&](){atransport* selected=nullptr;iterate_transports([&](const atransport* t){if(selected_transport(h,t)&&t->serial==serial_s)selected=const_cast<atransport*>(t);return true;});
        if(!selected)return;
        if(selected->id!=generation){result=VAB_STALE_DEVICE;return;}
        if(selected->GetConnectionState()==kCsUnauthorized||selected->GetConnectionState()==kCsAuthorizing){result=VAB_UNAUTHORIZED;return;}
        if(!selected->online)return;
        if(service==VAB_SERVICE_SHELL_V2_RAW&&!selected->has_feature(kFeatureShell2)){result=VAB_UNSUPPORTED;return;}
        std::string destination=service==VAB_SERVICE_ROOT?"root:":service==VAB_SERVICE_REMOUNT?"remount:":service==VAB_SERVICE_REBOOT?"reboot:":"shell,v2,raw:"+command_s;
        if(destination.size()+1>selected->get_max_payload()){result=VAB_INVALID;return;}
        int fds[2];if(adb_socketpair(fds)<0){result=VAB_IO_ERROR;return;}
        unique_fd local(fds[0]);op->fd.reset(fds[1]);
        int no_sigpipe=1;
        if(adb_setsockopt(local.get(),SOL_SOCKET,SO_NOSIGPIPE,&no_sigpipe,sizeof(no_sigpipe))<0 ||
           adb_setsockopt(op->fd.get(),SOL_SOCKET,SO_NOSIGPIPE,&no_sigpipe,sizeof(no_sigpipe))<0) {result=VAB_IO_ERROR;return;}
        auto* s=create_local_socket(std::move(local));s->transport=selected;op->local_id=s->id;
        op->original_ready=s->ready;op->original_close=s->close;s->ready=ready_hook;s->close=close_hook;socket_operations[s->id]=op;
        connect_to_remote(s,destination);result=VAB_OK;
    });
    if(result!=VAB_OK)return result;
    {std::lock_guard lock(h->mutex);h->operations.emplace(op->id,op);}
    if(service==VAB_SERVICE_SHELL_V2_RAW)op->writer=std::thread(writer_main,op);op->reader=std::thread(reader_main,op);op->launched=true;*out=op->id;return VAB_OK;
}
extern "C" int32_t vab_write(VabHost* h,VabOperationId id,VabBytes b,size_t* accepted) {
    if(!accepted||!valid_bytes(b,16*1024*1024))return VAB_INVALID;*accepted=0;auto op=find_operation(h,id);if(!op)return VAB_INVALID;if(op->service!=VAB_SERVICE_SHELL_V2_RAW)return VAB_UNSUPPORTED;
    std::lock_guard lock(op->input_mutex);if(op->done||op->requested_status||op->close_stdin)return VAB_INVALID;
    size_t n=std::min(b.size,h->max_input-op->queued_input);if(!n&&b.size)return VAB_WOULD_BLOCK;
    if(n){op->input.emplace_back(b.data,b.data+n);op->queued_input+=n;}*accepted=n;op->input_cv.notify_one();return VAB_OK;
}
extern "C" int32_t vab_close_stdin(VabHost* h,VabOperationId id) {auto op=find_operation(h,id);if(!op)return VAB_INVALID;if(op->service!=VAB_SERVICE_SHELL_V2_RAW)return VAB_UNSUPPORTED;std::lock_guard lock(op->input_mutex);if(op->done)return VAB_INVALID;op->close_stdin=true;op->input_cv.notify_one();return VAB_OK;}
extern "C" int32_t vab_cancel(VabHost* h,VabOperationId id) {auto op=find_operation(h,id);if(!op)return VAB_INVALID;request_stop(op,VAB_CANCELLED);return VAB_OK;}
extern "C" int32_t vab_next_event(VabHost* h,uint64_t wait,VabEvent* out) {
    if(!h||!out||wait>3600000)return VAB_INVALID;std::unique_lock lock(h->mutex);
    if(!h->events_cv.wait_for(lock,std::chrono::milliseconds(wait),[&](){return !h->events.empty()||h->stopped.load();}))return VAB_TIMEOUT;
    if(h->events.empty())return VAB_OFFLINE;
    auto e=h->events.front().release();h->events.pop_front();release_event_budget(h,e);
    // Serialize admission with stopping/disposal; queued events remain drainable
    // after the looper has gone away.
    {std::lock_guard shutdown_lock(h->shutdown_mutex);
     if(!h->stopping&&h->retry_devices.exchange(false))fdevent_run_on_looper([](){vab_transport_changed();});}
    e->event.serial={reinterpret_cast<const uint8_t*>(e->serial.data()),e->serial.size()};e->event.model={reinterpret_cast<const uint8_t*>(e->model.data()),e->model.size()};e->event.product={reinterpret_cast<const uint8_t*>(e->product.data()),e->product.size()};e->event.payload={e->bytes.data(),e->bytes.size()};e->event.private_event=e;*out=e->event;h->outstanding++;return VAB_OK;
}
extern "C" void vab_event_release(VabEvent* e) {if(!e||!e->private_event)return;delete static_cast<EventStorage*>(e->private_event);e->private_event=nullptr;if(auto h=active_host.load())h->outstanding--;}
static void shutdown_main(VabHost* h) {
    h->connector_cv.notify_all();
    if(h->connector.joinable())h->connector.join();
    if(h->watchdog.joinable())h->watchdog.join();
    std::vector<std::shared_ptr<Operation>> ops;{std::lock_guard lock(h->mutex);for(auto& [id,op]:h->operations)ops.push_back(op);}
    for(auto& op:ops)request_stop(op,VAB_CANCELLED);
    for(auto& op:ops)if(op->reader.joinable())op->reader.join();
    sync_loop([&](){if(h->native_usb)usb_cleanup();kick_all_transports();});
    sync_loop([](){});sync_loop([](){});sync_loop([](){fdevent_terminate_loop();});
    h->worker.join();vab_auth_clear();
    {std::lock_guard lock(h->shutdown_mutex);h->cleanup_complete=true;}
    h->shutdown_cv.notify_all();
}
extern "C" int32_t vab_host_shutdown(VabHost* h,uint64_t timeout) {
    if(!h||timeout>3600000)return VAB_INVALID;
    std::unique_lock lock(h->shutdown_mutex);
    if(!h->cleanup_started){h->cleanup_started=true;h->stopping=true;h->shutdown_worker=std::thread(shutdown_main,h);}
    if(!h->shutdown_cv.wait_for(lock,std::chrono::milliseconds(timeout),[&](){return h->cleanup_complete;}))return VAB_TIMEOUT;
    if(h->shutdown_worker.joinable())h->shutdown_worker.join();return VAB_OK;
}
extern "C" void vab_host_destroy(VabHost* h) {if(!h||!h->cleanup_complete||h->shutdown_worker.joinable()||h->outstanding)return;active_host=nullptr;delete h;}
