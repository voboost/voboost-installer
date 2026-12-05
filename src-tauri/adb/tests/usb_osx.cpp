// Exercise the production USB handle with a controllable IOKit interface.
#include "../overlay/client/usb_osx.cpp"

#include <latch>
#include <stdexcept>

namespace {
struct InterfaceFixture {
    struct Reference {
        IOUSBInterfaceInterface550* methods;
        InterfaceFixture* fixture;
    };

    IOUSBInterfaceInterface550 methods{};
    Reference reference{&methods, this};
    std::latch io_started{2};
    std::latch finish_io{1};
    unsigned closes = 0;
    unsigned releases = 0;

    InterfaceFixture() {
        methods.ReadPipe = [](void* self, UInt8, void*, UInt32*) { return WaitForClose(self); };
        methods.WritePipe = [](void* self, UInt8, void*, UInt32) { return WaitForClose(self); };
        methods.USBInterfaceClose = [](void* self) -> IOReturn {
            ++From(self).closes;
            return kIOReturnSuccess;
        };
        methods.Release = [](void* self) -> ULONG {
            ++From(self).releases;
            return 0;
        };
    }

    usb_handle* AddHandle() {
        auto handle = std::make_unique<usb_handle>();
        handle->interface = &reference.methods;
        handle->bulkIn = 1;
        handle->bulkOut = 2;
        auto* result = handle.get();
        AddDevice(std::move(handle));
        return result;
    }

    static InterfaceFixture& From(void* self) {
        return *static_cast<Reference*>(self)->fixture;
    }

    static IOReturn WaitForClose(void* self) {
        auto& fixture = From(self);
        fixture.io_started.count_down();
        fixture.finish_io.wait();
        return fixture.closes == 1 ? kIOReturnAborted : kIOReturnError;
    }
};
}  // namespace

void usb_kick_inflight() {
    InterfaceFixture fixture;
    auto* handle = fixture.AddHandle();
    char read_buffer;
    const char write_buffer = 'x';
    int received = 0;
    int sent = 0;
    auto reader = std::thread([&] { received = usb_read(handle, &read_buffer, 1); });
    auto writer = std::thread([&] { sent = usb_write(handle, &write_buffer, 1); });
    fixture.io_started.wait();

    usb_kick(handle);
    usb_kick(handle);
    const unsigned closes_during_io = fixture.closes;
    const unsigned releases_during_io = fixture.releases;
    fixture.finish_io.count_down();
    reader.join();
    writer.join();
    usb_close(handle);

    if (releases_during_io != 0) {
        throw std::runtime_error("kick released the IOKit interface during read and write");
    }
    if (closes_during_io != 1 || fixture.closes != 1 || fixture.releases != 1) {
        throw std::runtime_error("kick must close once and finalization must release once");
    }
    if (received != -1 || sent != -1) {
        throw std::runtime_error("interrupted USB transfers did not report failure");
    }
}

void usb_close_unstarted() {
    InterfaceFixture fixture;
    usb_close(fixture.AddHandle());

    if (fixture.closes != 1 || fixture.releases != 1) {
        throw std::runtime_error("finalization left an unstarted USB interface open or retained");
    }
}

