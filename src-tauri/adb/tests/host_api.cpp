// Narrow white-box tests compile the production host translation unit in place.
// This file is never listed in sources.json or linked into the installer.
#include "../host_api.cpp"

extern "C" bool vab_test_event_replacement(VabHost* h) {
    auto old=event(VAB_EVENT_DEVICE);old->serial="emulator-2048";old->event.device_generation=1;old->event.device_state=VAB_DEVICE_REMOVED;
    if(!emit(h,std::move(old)))return false;
    auto next=event(VAB_EVENT_DEVICE);next->serial="emulator-2048";next->model.assign(h->max_output+1,'m');next->event.device_generation=2;next->event.device_state=kCsDevice;
    if(emit(h,std::move(next)))return false;
    std::lock_guard lock(h->mutex);
    return h->events.size()==1&&h->events.front()->event.device_generation==1&&h->events.front()->event.device_state==VAB_DEVICE_REMOVED&&h->queued_output==0&&h->removal_events==1&&h->queued_removals==13;
}
extern "C" bool vab_test_pending_device_retry(VabHost* h) {
    auto e=event(VAB_EVENT_DEVICE);e->serial="emulator-2048";e->event.device_generation=1;e->event.device_state=VAB_DEVICE_REMOVED;
    if(!emit(h,std::move(e)))return false;h->retry_devices=true;return true;
}
extern "C" bool vab_test_control_overflow(VabHost* h,uint64_t id) {
    auto op=find_operation(h,id);if(!op||!op->opened||op->service==VAB_SERVICE_SHELL_V2_RAW)return false;
    auto* s=find_local_socket(op->local_id,0);if(!s)return false;
    // Deterministic pressure at the exact post-transport/pre-reader queue boundary.
    // The peer cannot drain this queue during this looper callback.
    s->packet_queue.append(Block(4*1024*1024));
    return s->enqueue(s,Block(1))<0;
}

extern "C" bool vab_test_input_stop_wakes(VabHost* host, bool cancel) {
    int fds[2];
    if (adb_socketpair(fds) < 0) return false;
    unique_fd peer(fds[0]);
    auto op = std::make_shared<Operation>();
    op->host = host;
    op->id = 1;
    op->fd.reset(fds[1]);
    peer.reset();

    // Hold the writer's mutex after checking the predicate but before waiting.
    // A publisher that escapes the mutex can finish and lose its notification here.
    std::unique_lock lock(op->input_mutex);
    if (op->done || op->requested_status) return false;
    auto stop = std::async(std::launch::async, [&] {
        if (cancel) request_stop(op, VAB_CANCELLED);
        else reader_main(op);
    });
    const auto early = stop.wait_for(200ms);

    // The predicate has already been checked, just as it has when wait(lock, pred)
    // releases the mutex and parks. Allow spurious wakes within the same deadline.
    const auto deadline = std::chrono::steady_clock::now() + 2s;
    bool woke;
    do {
        woke = op->input_cv.wait_until(lock, deadline) == std::cv_status::no_timeout;
    } while (woke && !op->done && !op->requested_status);
    lock.unlock();
    stop.get();

    if (cancel) reader_main(op);
    return early == std::future_status::timeout && woke;
}
