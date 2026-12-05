#include "voboost_adb_api.h"
#include "loopback.h"
#include "transport.h"
#include <Security/Security.h>
#include <arpa/inet.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <malloc/malloc.h>
#include <sys/socket.h>
#include <unistd.h>
#include <algorithm>
#include <atomic>
#include <array>
#include <chrono>
#include <cstdio>
#include <exception>
#include <fstream>
#include <future>
#include <condition_variable>
#include <mutex>
#include <map>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

// Keep the unchanged baseline linkable and report missing behavior at runtime.
extern "C" int32_t vab_host_attach_emulator(VabHost*, uint32_t)
    __attribute__((weak_import, visibility("default")));
using Bytes = std::vector<uint8_t>;
using Clock = std::chrono::steady_clock;
using namespace std::chrono_literals;
constexpr uint32_t cnxn=0x4e584e43, auth=0x48545541, open_command=0x4e45504f;
constexpr uint32_t okay=0x59414b4f, wrte=0x45545257, clse=0x45534c43, stls=0x534c5453;
constexpr uint32_t legacy=0x01000000, modern=0x01000001, max_payload=1024*1024;
static void require(bool condition, const std::string& text) { if(!condition)throw std::runtime_error(text); }
static VabBytes view(const std::string& s) {return {reinterpret_cast<const uint8_t*>(s.data()),s.size()};}
static VabBytes view(const Bytes& b) {return {b.data(),b.size()};}
static std::string copy(VabBytes b) {return b.size?std::string(reinterpret_cast<const char*>(b.data),b.size):"";}
static Bytes bytes(const std::string& s) {return {s.begin(),s.end()};}
static void word(Bytes& b,uint32_t n) {for(unsigned i=0;i<4;++i)b.push_back(static_cast<uint8_t>(n>>(8*i)));}
static uint32_t word(const uint8_t* b) {uint32_t n=0;for(unsigned i=0;i<4;++i)n|=uint32_t(b[i])<<(8*i);return n;}
static uint32_t sum(const Bytes& b) {uint32_t n=0;for(auto c:b)n+=c;return n;}
struct Socket {
    int fd=-1;
    Socket()=default; explicit Socket(int value):fd(value){}
    Socket(const Socket&)=delete; Socket& operator=(const Socket&)=delete;
    Socket(Socket&& other) noexcept:fd(other.fd){other.fd=-1;}
    Socket& operator=(Socket&& other) noexcept {close();fd=other.fd;other.fd=-1;return *this;}
    ~Socket(){close();}
    void close(){if(fd>=0){::close(fd);fd=-1;}}
    void configure() const {
        require(fcntl(fd,F_SETFL,O_NONBLOCK)==0&&fcntl(fd,F_SETFD,FD_CLOEXEC)==0,"test socket flags failed");
        int one=1;require(setsockopt(fd,SOL_SOCKET,SO_NOSIGPIPE,&one,sizeof(one))==0,"test no-SIGPIPE failed");
    }
    bool ready(short events,int milliseconds) const {
        pollfd p{fd,events,0};int n;
        do{n=poll(&p,1,milliseconds);}while(n<0&&errno==EINTR);
        require(n>=0,"peer poll failed");return n>0;
    }
    void send(const Bytes& b,bool fragmented=false) const {
        size_t offset=0;auto deadline=Clock::now()+5s;
        while(offset<b.size()) {
            require(Clock::now()<deadline,"peer write timed out");if(!ready(POLLOUT,100))continue;
            auto count=fragmented?std::min<size_t>(offset%7+1,b.size()-offset):b.size()-offset;
            auto n=::send(fd,b.data()+offset,count,0);
            if(n<0&&(errno==EAGAIN||errno==EINTR))continue;
            require(n>0,"peer write failed");offset+=static_cast<size_t>(n);
            if(fragmented)std::this_thread::sleep_for(1ms);
        }
    }
    Bytes receive(size_t count) const {
        Bytes b(count);size_t offset=0;auto deadline=Clock::now()+5s;
        while(offset<count) {
            require(Clock::now()<deadline,"peer read timed out");if(!ready(POLLIN,100))continue;
            auto n=recv(fd,b.data()+offset,count-offset,0);
            if(n<0&&(errno==EAGAIN||errno==EINTR))continue;
            require(n>0,"unexpected peer EOF");offset+=static_cast<size_t>(n);
        }return b;
    }
    void expect_closed(int milliseconds=1500) const {
        auto deadline=Clock::now()+std::chrono::milliseconds(milliseconds);std::array<uint8_t,4096>b{};
        while(Clock::now()<deadline) {
            if(!ready(POLLIN,50))continue;auto n=recv(fd,b.data(),b.size(),0);
            if(n==0||(n<0&&errno==ECONNRESET))return;
            if(n<0&&(errno==EAGAIN||errno==EINTR))continue;
            require(n>=0,"error waiting for peer close");
        }throw std::runtime_error("native socket did not close within bound");
    }
};
static Socket listener(uint16_t port) {
    Socket s(::socket(AF_INET,SOCK_STREAM,0));if(s.fd<0)return {};
    sockaddr_in a{};a.sin_family=AF_INET;a.sin_addr.s_addr=htonl(INADDR_LOOPBACK);a.sin_port=htons(port);
    if(bind(s.fd,reinterpret_cast<sockaddr*>(&a),sizeof(a))||listen(s.fd,4))return {};
    s.configure();return s;
}
struct Endpoints {
    uint32_t console=0;Socket raw,console_trap,server_trap;
    Endpoints() {
        // Known incorrect mappings must also reach only listeners owned by this test.
        for(unsigned i=0;i<10000;++i) {
            auto n=static_cast<uint16_t>(16000+2*((getpid()+i)%10000));
            auto a=listener(n),b=listener(n+1),c=listener(n+20000);
            if(a.fd<0||b.fd<0||c.fd<0)continue;
            console=n;console_trap=std::move(a);raw=std::move(b);server_trap=std::move(c);return;
        }throw std::runtime_error("could not reserve owned endpoints");
    }
    Socket accept() const {
        require(raw.ready(POLLIN,5000),"native host did not connect to raw N+1 endpoint");
        sockaddr_in a{};socklen_t size=sizeof(a);Socket s(::accept(raw.fd,reinterpret_cast<sockaddr*>(&a),&size));
        require(s.fd>=0&&a.sin_addr.s_addr==htonl(INADDR_LOOPBACK),"non-loopback peer");s.configure();return s;
    }
    void traps() const {require(!console_trap.ready(POLLIN,0),"host connected to console N");require(!server_trap.ready(POLLIN,0),"host connected to smart socket N+20000");}
    std::string serial() const{return "emulator-"+std::to_string(console);}
};
struct Packet {uint32_t command,first,second,checksum;Bytes payload;};
static Bytes packet(uint32_t command,uint32_t first=0,uint32_t second=0,const Bytes& payload={},bool zero=false) {
    Bytes b;for(auto n:{command,first,second,static_cast<uint32_t>(payload.size()),zero?0u:sum(payload),command^UINT32_MAX})word(b,n);
    b.insert(b.end(),payload.begin(),payload.end());return b;
}
static Packet read_packet(const Socket& s) {
    auto b=s.receive(24);auto command=word(b.data()),count=word(b.data()+12);
    require(word(b.data()+20)==(command^UINT32_MAX)&&count<=max_payload,"invalid host packet header");
    return {command,word(b.data()+4),word(b.data()+8),word(b.data()+16),s.receive(count)};
}
static void initial(const Socket& s) {
    auto p=read_packet(s);std::string text(p.payload.begin(),p.payload.end());
    require(p.command==cnxn&&p.first==modern,"expected raw CNXN, not a smart socket request");
    require(p.checksum==sum(p.payload),"invalid host initial checksum");
    require(text.starts_with("host::")&&text.find("shell_v2")!=std::string::npos,"host CNXN features missing");
}
static std::string banner(bool shell=true){return std::string("device::ro.product.name=loopback-proof;ro.product.model=OwnedPeer;features=")+(shell?"shell_v2":"");}
struct Event {
    uint32_t type=0,state=0,has_exit=0;uint64_t operation=0,generation=0;int status=0,exit=0;
    std::string serial,model,product;Bytes payload;
};
struct Result {bool opened=false,terminal=false,has_exit=false;int status=0,exit=0;Bytes output,error;};
struct Host {
    VabHost* value=nullptr;std::string serial;uint64_t generation=0;bool stopped=false;
    explicit Host(const std::string& directory="",uint64_t output_budget=0) {
        VabHostConfig c{};c.struct_size=sizeof(c);c.abi_version=1;c.key_directory=view(directory);c.maximum_queued_input_bytes=4096;c.maximum_queued_output_bytes=output_budget;c.native_usb=0;
        require(vab_host_create(&c,&value)==VAB_OK,"host creation failed");auto deadline=Clock::now()+5s;
        for(;;){require(Clock::now()<deadline,"HOST_READY missing");if(next().type==VAB_EVENT_HOST_READY)break;}
    }
    ~Host() {
        if(!value)return;if(!stopped&&vab_host_shutdown(value,5000)!=VAB_OK)std::abort();
        for(;;){VabEvent e{};auto status=vab_next_event(value,0,&e);if(status==VAB_OFFLINE)break;if(status!=VAB_OK)std::abort();vab_event_release(&e);}
        vab_host_destroy(value);
    }
    Event next(uint64_t timeout=100) const {
        VabEvent e{};auto status=vab_next_event(value,timeout,&e);if(status==VAB_TIMEOUT)return {};
        require(status==VAB_OK,"event read failed");Event out{e.type,e.device_state,e.has_remote_exit_code,e.operation,e.device_generation,e.status,e.remote_exit_code,copy(e.serial),copy(e.model),copy(e.product),{}};
        if(e.payload.size)out.payload.assign(e.payload.data,e.payload.data+e.payload.size);vab_event_release(&e);
        if(out.type==VAB_EVENT_DEVICE&&!serial.empty())require(out.serial==serial,"unselected device event exposed");return out;
    }
    void attach(const Endpoints& e) {
        require(vab_host_attach_emulator!=nullptr,"missing native loopback attachment");serial=e.serial();
        require(vab_host_attach_emulator(value,e.console)==VAB_OK,"owned emulator attach failed");
    }
    uint64_t device(uint32_t state,uint64_t previous=0) {
        auto deadline=Clock::now()+5s;
        while(Clock::now()<deadline) {
            auto e=next();if(e.type!=VAB_EVENT_DEVICE||e.state!=state)continue;
            if(state==VAB_DEVICE_REMOVED?previous&&e.generation!=previous:e.generation==previous)continue;
            require(e.generation!=0,"zero device generation");
            if(state==7){require(e.model=="OwnedPeer"&&e.product=="loopback-proof","CNXN metadata missing");generation=e.generation;}return e.generation;
        }throw std::runtime_error("expected device state missing: "+std::to_string(state));
    }
    uint64_t open(const std::string& command,uint32_t service=VAB_SERVICE_SHELL_V2_RAW) const {
        uint64_t id=0;require(vab_open(value,view(serial),generation,service,view(command),10000,&id)==VAB_OK&&id!=0,"stream open failed");return id;
    }
    std::map<uint64_t,Result> wait(std::initializer_list<uint64_t> ids) const {
        std::map<uint64_t,Result> out;for(auto id:ids)out.emplace(id,Result{});auto deadline=Clock::now()+10s;
        while(std::any_of(out.begin(),out.end(),[](const auto& p){return !p.second.terminal;})) {
            require(Clock::now()<deadline,"terminal event timed out");auto e=next();auto it=out.find(e.operation);if(it==out.end())continue;auto& r=it->second;
            if(e.type==VAB_EVENT_OPENED){require(!r.opened,"duplicate OPENED");r.opened=true;}
            if(e.type==VAB_EVENT_STDOUT||e.type==VAB_EVENT_STDERR){require(r.opened&&!r.terminal,"data outside stream lifetime");auto& b=e.type==VAB_EVENT_STDOUT?r.output:r.error;b.insert(b.end(),e.payload.begin(),e.payload.end());}
            if(e.type==VAB_EVENT_TERMINAL){require(!r.terminal,"duplicate terminal");r.terminal=true;r.status=e.status;r.exit=e.exit;r.has_exit=e.has_exit;}
        }return out;
    }
    void stop() {
        auto start=Clock::now();auto first=vab_host_shutdown(value,0);
        require((first==VAB_OK||first==VAB_TIMEOUT)&&Clock::now()-start<250ms,"zero-time shutdown blocked");
        require(vab_host_shutdown(value,5000)==VAB_OK,"shutdown retry failed");
        require(Clock::now()-start<2500ms,"shutdown failed to interrupt socket I/O");stopped=true;
    }
};
static void online(Host& h,const Socket& s,uint32_t version=modern,bool shell=true,bool zero=false){initial(s);s.send(packet(cnxn,version,max_payload,bytes(banner(shell)),zero),true);h.device(7);}
struct Stream {uint64_t operation;uint32_t local,remote;};
static Stream begin(Host& h,const Socket& s,const std::string& command,uint32_t service=VAB_SERVICE_SHELL_V2_RAW) {
    auto id=h.open(command,service);auto p=read_packet(s);
    std::string destination=service==VAB_SERVICE_ROOT?"root:":service==VAB_SERVICE_REMOUNT?"remount:":service==VAB_SERVICE_REBOOT?"reboot:":"shell,v2,raw:"+command;
    auto expected=bytes(destination);expected.push_back(0);
    require(p.command==open_command&&p.first&&p.second==0&&p.payload==expected,"incorrect exact A_OPEN service");
    auto remote=p.first+1000;s.send(packet(okay,remote,p.first));return {id,p.first,remote};
}
static void ack(const Socket& s,const Stream& stream){auto p=read_packet(s);require(p.command==okay&&p.first==stream.local&&p.second==stream.remote,"stream ACK mismatch");}
static void frame(Bytes& out,uint8_t id,const Bytes& data){out.push_back(id);word(out,static_cast<uint32_t>(data.size()));out.insert(out.end(),data.begin(),data.end());}
static void reply(const Socket& s,const Stream& stream,const Bytes& output,const Bytes& error={},uint8_t exit=0) {
    Bytes b;frame(b,1,output);frame(b,2,error);frame(b,3,{exit});size_t offset=0;
    while(offset<b.size()) {
        auto count=std::min<size_t>(offset<10?1+offset%3:8191,b.size()-offset);
        s.send(packet(wrte,stream.remote,stream.local,{b.begin()+offset,b.begin()+offset+count}));offset+=count;
        if(offset<b.size())ack(s,stream);
    }
}
static Bytes stdin_eof(const Socket& s,const Stream& stream) {
    Bytes framing,input;
    for(;;) {
        auto p=read_packet(s);require(p.command==wrte&&p.first==stream.local&&p.second==stream.remote,"unexpected upload packet");
        s.send(packet(okay,stream.remote,stream.local));framing.insert(framing.end(),p.payload.begin(),p.payload.end());
        while(framing.size()>=5) {
            auto n=word(framing.data()+1);require(n<=max_payload,"oversized shell frame");if(framing.size()<n+5)break;
            auto type=framing[0];require(type==0||(type==4&&n==0),"unexpected shell stdin frame");
            if(type==0)input.insert(input.end(),framing.begin()+5,framing.begin()+5+n);framing.erase(framing.begin(),framing.begin()+5+n);
            if(type==4){require(framing.empty(),"bytes after CloseStdin");return input;}
        }
    }
}
static void success(const Result& r,const Bytes& output={},const Bytes& error={},int exit=0){require(r.opened&&r.terminal&&r.status==VAB_OK&&r.has_exit&&r.exit==exit&&r.output==output&&r.error==error,"shell result mismatch");}

static void selection() {
    VabHostConfig c{};c.struct_size=sizeof(c);c.abi_version=1;c.native_usb=2;VabHost* ignored=nullptr;
    require(vab_host_create(&c,&ignored)==VAB_INVALID,"invalid native_usb accepted");
    Endpoints e,other;Host h;
    require(vab_host_attach_emulator!=nullptr,"missing native loopback attachment");
    require(vab_host_attach_emulator(nullptr,e.console)==VAB_INVALID,"null host accepted");
    for(uint32_t n:{0u,1u,1023u,1025u,65535u,65536u,UINT32_MAX})require(vab_host_attach_emulator(h.value,n)==VAB_INVALID,"invalid console port accepted");
    h.attach(e);require(vab_host_attach_emulator(h.value,e.console)==VAB_OK,"same target is not idempotent");
    require(vab_host_attach_emulator(h.value,other.console)==VAB_INVALID,"immutable target replacement did not return INVALID");
    auto s=e.accept();online(h,s);require(!other.raw.ready(POLLIN,0),"different target connected");
    uint64_t id=0;std::string wrong="emulator-"+std::to_string(e.console+2),command="x";
    require(vab_open(h.value,view(wrong),h.generation,1,view(command),1000,&id)==VAB_OFFLINE,"different serial selected");
    require(vab_open(h.value,view(h.serial),h.generation+1,1,view(command),1000,&id)==VAB_STALE_DEVICE,"stale generation accepted");
    e.traps();h.stop();s.expect_closed();require(vab_host_attach_emulator(h.value,e.console)==VAB_INVALID,"stopped host accepted attach");
}
static void shell_stream() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto stream=begin(h,s,"binary-output");
    require(vab_close_stdin(h.value,stream.operation)==VAB_OK,"CloseStdin rejected");require(stdin_eof(s,stream).empty(),"empty stdin changed");
    Bytes output{0,1,255,13,10,0,65},error{'e',0,'r',13,10};reply(s,stream,output,error,255);
    success(h.wait({stream.operation}).at(stream.operation),output,error,255);e.traps();
}
static void upload() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto stream=begin(h,s,"upload");Bytes input(256*1024+7);
    for(size_t i=0;i<input.size();++i)input[i]=static_cast<uint8_t>((i*73)^(i>>7));
    std::exception_ptr error;
    std::thread peer([&]{try{auto actual=stdin_eof(s,stream);require(actual==input,"upload bytes changed before EOF");reply(s,stream,actual,{},7);}catch(...){error=std::current_exception();}});
    size_t offset=0;bool partial=false;auto deadline=Clock::now()+10s;
    try {
        while(offset<input.size()) {
            require(Clock::now()<deadline,"upload backpressure did not clear");size_t accepted=0;
            auto status=vab_write(h.value,stream.operation,{input.data()+offset,input.size()-offset},&accepted);
            require((status==VAB_OK||status==VAB_WOULD_BLOCK)&&accepted<=4096,"input admission bound broken");
            partial|=accepted<input.size()-offset;offset+=accepted;if(!accepted)std::this_thread::sleep_for(1ms);
        }
        require(partial&&vab_close_stdin(h.value,stream.operation)==VAB_OK,"upload EOF failed");
        auto result=h.wait({stream.operation}).at(stream.operation);peer.join();if(error)std::rethrow_exception(error);success(result,input,{},7);
    } catch(...) {shutdown(s.fd,SHUT_RDWR);if(peer.joinable())peer.join();throw;}
}
static void cancel() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto a=begin(h,s,"held"),b=begin(h,s,"survivor");
    require(vab_cancel(h.value,a.operation)==VAB_OK,"cancel failed");auto p=read_packet(s);
    require(p.command==clse&&p.first==a.local&&p.second==a.remote,"cancel did not close exact stream");
    require(vab_close_stdin(h.value,b.operation)==VAB_OK,"survivor EOF rejected");stdin_eof(s,b);reply(s,b,bytes("alive"));
    auto results=h.wait({a.operation,b.operation});require(results.at(a.operation).status==VAB_CANCELLED,"cancel terminal mismatch");success(results.at(b.operation),bytes("alive"));
}
static void unauthorized() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();initial(s);s.send(packet(auth,1,0,Bytes(20,0x43)),true);h.generation=h.device(2);
    uint64_t id=0;std::string command="forbidden";
    require(vab_open(h.value,view(h.serial),h.generation,1,view(command),1000,&id)==VAB_UNAUTHORIZED,"unauthorized transport accepted stream");
    require(!s.ready(POLLIN,100),"keyless AUTH emitted data or service request");
}
static SecKeyRef public_key(const std::string& directory) {
    std::ifstream input(directory+"/adbkey",std::ios::binary);std::string pem{std::istreambuf_iterator<char>(input),{}};
    Bytes der;unsigned bits=0,value=0;const std::string alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    auto first=pem.find('\n'),last=pem.find("-----END");require(first!=std::string::npos&&last!=std::string::npos,"owned key PEM missing");
    for(size_t i=first;i<last;++i){auto n=alphabet.find(pem[i]);if(n==std::string::npos)continue;value=(value<<6)|static_cast<unsigned>(n);bits+=6;if(bits>=8){bits-=8;der.push_back(static_cast<uint8_t>(value>>bits));}}
    auto data=CFDataCreate(nullptr,der.data(),der.size());const void* keys[]{kSecAttrKeyType,kSecAttrKeyClass};const void* values[]{kSecAttrKeyTypeRSA,kSecAttrKeyClassPrivate};
    auto attrs=CFDictionaryCreate(nullptr,keys,values,2,&kCFTypeDictionaryKeyCallBacks,&kCFTypeDictionaryValueCallBacks);CFErrorRef error=nullptr;
    auto key=SecKeyCreateWithData(data,attrs,&error);CFRelease(data);CFRelease(attrs);if(error)CFRelease(error);require(key!=nullptr,"owned key import failed");
    auto result=SecKeyCopyPublicKey(key);CFRelease(key);require(result!=nullptr,"owned public key missing");return result;
}
static void signature(const std::string& fixture) {
    Endpoints e;std::string directory=fixture+"/keys";Host h(directory);auto key=public_key(directory);h.attach(e);auto s=e.accept();initial(s);
    Bytes challenge(20,0x43);challenge.front()=0;challenge.back()=255;s.send(packet(auth,1,0,challenge),true);auto p=read_packet(s);
    require(p.command==auth&&p.first==2&&p.payload.size()==256,"AUTH signature packet malformed");
    auto digest=CFDataCreate(nullptr,challenge.data(),challenge.size()),signed_data=CFDataCreate(nullptr,p.payload.data(),p.payload.size());CFErrorRef error=nullptr;
    bool verified=SecKeyVerifySignature(key,kSecKeyAlgorithmRSASignatureDigestPKCS1v15SHA1,digest,signed_data,&error);
    CFRelease(key);CFRelease(digest);CFRelease(signed_data);if(error)CFRelease(error);require(verified,"actual AUTH signature verification failed");
    s.send(packet(auth,1,0,challenge));auto fallback=read_packet(s);std::ifstream file(directory+"/adbkey.pub",std::ios::binary);std::string expected{std::istreambuf_iterator<char>(file),{}};
    while(!expected.empty()&&(expected.back()=='\n'||expected.back()=='\r'))expected.pop_back();auto public_bytes=bytes(expected);public_bytes.push_back(0);
    require(fallback.command==auth&&fallback.first==3&&fallback.payload==public_bytes,"AUTH public fallback mismatch");
    s.send(packet(cnxn,modern,max_payload,bytes(banner())));h.device(7);auto stream=begin(h,s,"authenticated");reply(s,stream,bytes("authorized"));success(h.wait({stream.operation}).at(stream.operation),bytes("authorized"));
}
static void missing_shell() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s,modern,false);uint64_t id=0;std::string command="unsupported";
    require(vab_open(h.value,view(h.serial),h.generation,1,view(command),1000,&id)==VAB_UNSUPPORTED,"missing shell_v2 ignored");require(!s.ready(POLLIN,100),"unsupported shell sent A_OPEN");
}
static void malformed(const std::string& name) {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();initial(s);auto p=packet(cnxn,legacy,max_payload,bytes(banner()));
    if(name=="malformed-magic")p[20]^=1;
    if(name=="malformed-size"){p.resize(24);for(unsigned i=12;i<16;++i)p[i]=255;}
    if(name=="malformed-checksum")p[16]^=1;
    if(name=="truncated-header"||name=="packet-deadline")p.resize(9);
    if(name=="truncated-payload")p.resize(29);
    if(name=="stls")p=packet(stls,legacy);
    s.send(p);if(name=="truncated-header"||name=="truncated-payload")require(shutdown(s.fd,SHUT_WR)==0,"peer EOF failed");
    s.expect_closed(name=="packet-deadline"?6500:1500);require(vab_host_scan(h.value)==VAB_OK,"host failed after malformed packet");
    uint64_t id=0;std::string command="forbidden";require(vab_open(h.value,view(h.serial),1,1,view(command),1000,&id)!=VAB_OK,"malformed peer became usable");e.traps();
}
static void reconnect() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto first=h.generation;s.close();h.device(VAB_DEVICE_REMOVED,first);
    auto silent = e.accept();
    initial(silent);
    silent.expect_closed(6500);
    auto next=e.accept();initial(next);next.send(packet(cnxn,modern,max_payload,bytes(banner())));h.device(7,first);require(h.generation!=first,"reconnect reused generation");
    uint64_t id=0;std::string command="stale";require(vab_open(h.value,view(h.serial),first,1,view(command),1000,&id)==VAB_STALE_DEVICE,"stale reconnect generation accepted");
    auto stream=begin(h,next,"fresh");reply(next,stream,bytes("fresh"));success(h.wait({stream.operation}).at(stream.operation),bytes("fresh"));e.traps();
}
static void shutdown_io(const std::string& name) {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();
    if(name=="shutdown-write") {
        int small=1024;require(setsockopt(s.fd,SOL_SOCKET,SO_RCVBUF,&small,sizeof(small))==0,"peer receive bound failed");online(h,s);auto stream=begin(h,s,"blocked-writer");
        Bytes input(65536,0x65);bool blocked=false;size_t total=0;unsigned blocked_cycles=0;
        for(unsigned attempt=0;attempt<4000;++attempt) {
            size_t accepted=0;auto status=vab_write(h.value,stream.operation,view(input),&accepted);require(status==VAB_OK||status==VAB_WOULD_BLOCK,"blocked write failed unexpectedly");total+=accepted;
            blocked_cycles=status==VAB_WOULD_BLOCK?blocked_cycles+1:0;
            if(blocked_cycles>=100&&total>0){blocked=true;break;}std::this_thread::sleep_for(1ms);
        }require(blocked,"blocked-writer scenario did not produce backpressure");
    } else {initial(s);if(name=="shutdown-partial"){auto p=packet(cnxn,legacy);p.resize(9);s.send(p);}}
    h.stop();s.expect_closed();e.traps();
}
static void checksums() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s,legacy);auto stream=begin(h,s,"legacy-checksum");reply(s,stream,bytes("checked"));success(h.wait({stream.operation}).at(stream.operation),bytes("checked"));
}
static void controls() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s,modern,true,true);
    for(uint32_t service:{VAB_SERVICE_ROOT,VAB_SERVICE_REMOUNT,VAB_SERVICE_REBOOT}) {
        auto stream=begin(h,s,"",service);size_t accepted=0;Bytes input{1};
        require(vab_write(h.value,stream.operation,view(input),&accepted)==VAB_UNSUPPORTED&&vab_close_stdin(h.value,stream.operation)==VAB_UNSUPPORTED,"control accepted stdin");
        Bytes output{0,1,255,13,10};s.send(packet(wrte,stream.remote,stream.local,output,true));ack(s,stream);s.send(packet(clse,stream.remote,stream.local,{},true));
        auto p=read_packet(s);require(p.command==clse,"control close not acknowledged");auto result=h.wait({stream.operation}).at(stream.operation);
        require(result.opened&&result.status==VAB_OK&&!result.has_exit&&result.output==output,"raw control result mismatch");
    }
}
static void transport_io(bool deadline_test) {
    Endpoints e;std::atomic<bool> stopping{false};auto connection=vab_connect_emulator(e.console,stopping);
    require(connection!=nullptr,"direct owned connection failed");auto s=e.accept();int small=1024;
    require(setsockopt(s.fd,SOL_SOCKET,SO_RCVBUF,&small,sizeof(small))==0,"direct peer receive bound failed");
    std::atomic<unsigned> completed{0};std::atomic<bool> finished{false},write_result{true},read_result{true};
    auto start=Clock::now();
    std::thread writer([&]{
        apacket p;p.msg={wrte,1,2,max_payload,0,wrte^UINT32_MAX};p.payload.resize(max_payload);std::fill(p.payload.begin(),p.payload.end(),0x65);
        for(unsigned i=0;i<128;++i){if(!connection->Write(&p)){write_result=false;break;}completed++;}
        finished=true;
    });
    if(deadline_test) {
        writer.join();require(!write_result&&Clock::now()-start<7500ms,"native write deadline failed");
        require(Clock::now()-start>=4s,"write deadline scenario did not block");connection->Close();
    } else {
        std::thread reader([&]{apacket p;read_result=connection->Read(&p);});
        unsigned stable=0,previous=completed.load();
        while(stable<20&&!finished&&Clock::now()-start<2s){std::this_thread::sleep_for(5ms);auto current=completed.load();stable=current==previous?stable+1:0;previous=current;}
        bool was_blocked=stable>=20&&!finished;auto close_start=Clock::now();connection->Close();connection->Close();
        writer.join();reader.join();require(was_blocked,"native write did not block before Close");
        require(!write_result&&!read_result&&Clock::now()-close_start<1500ms,"Close did not interrupt concurrent native read/write");
    }
    s.expect_closed();e.traps();
}
static void noop_signal(int) {}
static void packet_eintr_deadline() {
    Endpoints e;std::atomic<bool> stopping{false};auto connection=vab_connect_emulator(e.console,stopping);
    require(connection!=nullptr,"EINTR owned connection failed");auto s=e.accept();s.send({static_cast<uint8_t>(cnxn)});
    struct Handler {
        struct sigaction previous{};bool installed=false;
        Handler(){struct sigaction action{};action.sa_handler=noop_signal;action.sa_flags=0;sigemptyset(&action.sa_mask);require(sigaction(SIGUSR1,&action,&previous)==0,"SIGUSR1 handler installation failed");installed=true;}
        ~Handler(){if(installed)sigaction(SIGUSR1,&previous,nullptr);}
        void restore(){require(sigaction(SIGUSR1,&previous,nullptr)==0,"SIGUSR1 handler restoration failed");installed=false;}
    } handler;
    std::atomic<bool> finished{false},read_result{true};std::atomic<int> mask_status{0};std::atomic<int64_t> elapsed{0};
    auto start=Clock::now();
    std::thread reader([&]{
        sigset_t signal_set,previous;sigemptyset(&signal_set);sigaddset(&signal_set,SIGUSR1);
        mask_status=pthread_sigmask(SIG_UNBLOCK,&signal_set,&previous);
        auto read_start=Clock::now();apacket p;read_result=connection->Read(&p);
        elapsed=std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now()-read_start).count();
        if(mask_status==0)mask_status=pthread_sigmask(SIG_SETMASK,&previous,nullptr);finished=true;
    });
    unsigned requests=0;int signal_error=0;
    while(!finished&&Clock::now()-start<6200ms) {
        auto status=pthread_kill(reader.native_handle(),SIGUSR1);
        if(status!=0&&!(status==ESRCH&&finished)){signal_error=status;break;}
        if(status==0)requests++;std::this_thread::sleep_for(20ms);
    }
    while(!finished&&Clock::now()-start<6700ms)std::this_thread::sleep_for(10ms);
    bool forced_close=!finished;connection->Close();reader.join();handler.restore();
    std::printf("packet EINTR read elapsed_ms=%lld signal_requests=%u forced_close=%d\n",static_cast<long long>(elapsed.load()),requests,forced_close);
    require(signal_error==0&&mask_status==0&&requests>=100,"targeted EINTR setup failed");
    require(!forced_close&&!read_result&&elapsed>=4000&&elapsed<5800,"EINTR delayed absolute packet deadline");
    s.expect_closed();e.traps();
}
static void on_loop(std::function<void()> function) {
    auto promise=std::make_shared<std::promise<void>>();auto future=promise->get_future();
    fdevent_run_on_looper([promise,function=std::move(function)]{try{function();promise->set_value();}catch(...){promise->set_exception(std::current_exception());}});future.get();
}
struct PausedLoop {
    struct State {std::mutex mutex;std::condition_variable changed;bool entered=false,released=false;};
    std::shared_ptr<State> state=std::make_shared<State>();
    PausedLoop() {
        auto shared=state;fdevent_run_on_looper([shared]{std::unique_lock lock(shared->mutex);shared->entered=true;shared->changed.notify_all();shared->changed.wait(lock,[&]{return shared->released;});});
        std::unique_lock lock(state->mutex);bool entered=state->changed.wait_for(lock,5s,[&]{return state->entered;});
        if(!entered){state->released=true;state->changed.notify_all();}require(entered,"owned looper pause failed");
    }
    ~PausedLoop(){release();}
    void release(){std::lock_guard lock(state->mutex);state->released=true;state->changed.notify_all();}
};
struct SinkConnection final:Connection {
    std::atomic<bool> stopped{false};
    bool Start() override{return true;}void Stop() override{stopped=true;}
    bool Write(std::unique_ptr<apacket>) override{return !stopped;}
    bool DoTlsHandshake(RSA*,std::string*) override{return false;}
};
static std::unique_ptr<apacket> ignored_packet(size_t size) {
    auto p=std::make_unique<apacket>();p->msg={wrte,0,0,static_cast<uint32_t>(size),0,wrte^UINT32_MAX};p->payload.resize(size);std::fill(p->payload.begin(),p->payload.end(),0x65);return p;
}
static void packet_backlog() {
    Host host;size_t large=0,small=0;bool large_rejected=false,small_rejected=false,recovered=false;
    auto make_transport=[] {auto* t=new atransport(kTransportLocal,kCsOffline);t->SetConnection(std::make_shared<SinkConnection>());return t;};
    auto* first=make_transport();
    {PausedLoop pause;for(unsigned i=0;i<8;++i){if(!first->HandleRead(ignored_packet(max_payload))){large_rejected=true;break;}large++;}}
    on_loop([]{});on_loop([&]{delete first;});
    auto* second=make_transport();
    {PausedLoop pause;for(unsigned i=0;i<66;++i){if(!second->HandleRead(ignored_packet(1))){small_rejected=true;break;}small++;}}
    on_loop([]{});on_loop([&]{delete second;});
    auto* fresh=make_transport();bool first_read=fresh->HandleRead(ignored_packet(max_payload));on_loop([]{});
    bool second_read=fresh->HandleRead(ignored_packet(max_payload));on_loop([]{});recovered=first_read&&second_read;on_loop([&]{delete fresh;});
    std::printf("packet backlog large_accepted=%zu small_accepted=%zu rejected=%d/%d recovered=%d\n",large,small,large_rejected,small_rejected,recovered);
    require(large_rejected&&large==4&&small_rejected&&small==64&&recovered,"native packet admission exceeded 4MiB/64 packets or did not recover");
}
static size_t allocated_bytes() {malloc_statistics_t statistics{};malloc_zone_statistics(nullptr,&statistics);return statistics.size_in_use;}
static void malformed_ack_leak() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto stream=begin(h,s,"ack-allocation");
    Bytes warm{'w'};size_t accepted=0;require(vab_write(h.value,stream.operation,view(warm),&accepted)==VAB_OK&&accepted==1,"ACK warmup failed");
    auto warm_packet=read_packet(s);require(warm_packet.command==wrte,"ACK warmup did not reach peer");s.send(packet(okay,stream.remote,stream.local));on_loop([]{});
    auto before=allocated_bytes();Bytes bad_payload(64*1024,0x65);
    for(unsigned i=0;i<32;++i){s.send(packet(okay,stream.remote,stream.local,bad_payload));std::this_thread::sleep_for(2ms);}
    s.send(packet(okay,stream.remote,stream.local));s.send(packet(open_command,9000,0,{'x',0}));
    auto marker=read_packet(s);require(marker.command==clse&&marker.first==0&&marker.second==9000,"final valid ACK processing marker missing");on_loop([]{});
    auto after=allocated_bytes();size_t retained=after>before?after-before:0;
    require(vab_cancel(h.value,stream.operation)==VAB_OK,"ACK allocation stream cleanup failed");h.wait({stream.operation});
    std::printf("ACK allocation before=%zu after=%zu retained=%zu malformed_payload_bytes=%u\n",before,after,retained,32u*64u*1024u);
    require(retained<1024*1024,"malformed ACK packets retain payload allocations");e.traps();
}
static void device_event_budget() {
    constexpr size_t budget=4096;Endpoints e;Host h("",budget);h.attach(e);auto s=e.accept();initial(s);h.generation=h.device(5);
    std::string huge="device::ro.product.name="+std::string(64*1024,'p')+";ro.product.model="+std::string(64*1024,'m')+";features=shell_v2";
    auto data=packet(cnxn,modern,max_payload,bytes(huge));auto marker=packet(open_command,9001,0,{'x',0});data.insert(data.end(),marker.begin(),marker.end());s.send(data);
    bool oversized_closed=false;
    try{auto response=read_packet(s);require(response.command==clse&&response.second==9001,"oversized metadata processing marker missing");}
    catch(const std::runtime_error& error){if(std::string(error.what())!="unexpected peer EOF")throw;oversized_closed=true;}
    on_loop([]{});size_t metadata=0,events=0;bool oversized_online=false;
    for(;;){auto event=h.next(0);if(!event.type)break;events++;metadata+=event.serial.size()+event.model.size()+event.product.size()+event.payload.size();oversized_online|=event.type==VAB_EVENT_DEVICE&&event.state==7&&event.model.size()+event.product.size()>budget;}
    s.close();auto next=e.accept();online(h,next);auto generation=h.generation;auto stream=begin(h,next,"",VAB_SERVICE_REMOUNT);
    for(;;){auto event=h.next();if(event.operation==stream.operation&&event.type==VAB_EVENT_OPENED)break;}
    next.send(packet(wrte,stream.remote,stream.local,Bytes(budget,0x65)));ack(next,stream);std::this_thread::sleep_for(100ms);next.close();
    bool producer_removed=false;auto removal_deadline=Clock::now()+5s;
    while(!producer_removed&&Clock::now()<removal_deadline){on_loop([&]{producer_removed=true;iterate_transports([&](const atransport* t){if(t->id==generation)producer_removed=false;return true;});});if(!producer_removed)std::this_thread::sleep_for(5ms);}
    require(producer_removed,"transport EOF was not processed while event consumer was held");
    size_t output=0;bool removed=false,terminal=false;auto deadline=Clock::now()+5s;
    while(Clock::now()<deadline&&(!removed||!terminal)) {
        auto event=h.next();if(event.operation==stream.operation&&event.type==VAB_EVENT_STDOUT)output+=event.payload.size();
        if(event.operation==stream.operation&&event.type==VAB_EVENT_TERMINAL)terminal=true;
        if(event.type==VAB_EVENT_DEVICE&&event.generation==generation&&event.state==VAB_DEVICE_REMOVED)removed=true;
    }
    std::printf("device events drained_bytes=%zu events=%zu oversized_online=%d oversized_closed=%d full_payload=%zu removed=%d\n",metadata,events,oversized_online,oversized_closed,output,removed);
    require(metadata<=budget+1024&&events<=4096&&!oversized_online&&oversized_closed,"device metadata bypassed output admission or left stale online state");
    require(output==budget&&removed&&terminal,"full output budget lost device removal or stream terminal");e.traps();
}
static std::pair<Socket,Socket> local_pair() {
    int descriptors[2];require(socketpair(AF_UNIX,SOCK_STREAM,0,descriptors)==0,"owned local socketpair failed");
    Socket a(descriptors[0]),b(descriptors[1]);a.configure();b.configure();int size=1024;
    require(setsockopt(a.fd,SOL_SOCKET,SO_SNDBUF,&size,sizeof(size))==0,"owned local send buffer failed");return {std::move(a),std::move(b)};
}
static void socket_backlog() {
    Host host;auto a=local_pair(),b=local_pair(),survivor=local_pair(),tiny=local_pair();bool overflow=false,survived=false,block_overflow=false;size_t peak=0,peak_blocks=0;
    std::array<uint8_t,4096> preload{};
    for(;;){auto n=::send(tiny.first.fd,preload.data(),preload.size(),0);if(n<0&&(errno==EAGAIN||errno==EWOULDBLOCK))break;require(n>0,"tiny socket backlog preload failed");}
    on_loop([&]{
        atransport transport(kTransportLocal,kCsOffline);
        auto create=[&](Socket& socket){auto* local=create_local_socket(unique_fd(socket.fd));socket.fd=-1;local->transport=&transport;return local;};
        auto* first=create(a.first);auto* second=create(b.first);auto* third=create(survivor.first);auto second_id=second->id,third_id=third->id;
        for(unsigned i=0;i<3;++i){Block block(max_payload);std::fill(block.begin(),block.end(),0x65);first->enqueue(first,std::move(block));}
        first->close(first);
        for(unsigned i=0;i<4;++i){auto* current=find_local_socket(second_id,0);if(!current){overflow=true;break;}Block block(max_payload);std::fill(block.begin(),block.end(),0x65);current->enqueue(current,std::move(block));current=find_local_socket(second_id,0);if(!current){overflow=true;break;}peak=std::max(peak,first->packet_queue.size()+current->packet_queue.size());}
        auto* current=find_local_socket(third_id,0);if(current){Block block(std::string("alive"));current->enqueue(current,std::move(block));survived=find_local_socket(third_id,0)!=nullptr;}
        first->close(first);for(auto id:{second_id,third_id})if(auto* local=find_local_socket(id,0)){local->has_write_error=true;local->close(local);}
        auto* small=create(tiny.first);auto small_id=small->id;
        for(unsigned i=0;i<258;++i){auto* current=find_local_socket(small_id,0);if(!current){block_overflow=true;break;}Block block(1);block[0]='t';current->enqueue(current,std::move(block));current=find_local_socket(small_id,0);if(!current){block_overflow=true;break;}peak_blocks=std::max(peak_blocks,current->packet_queue.iovecs().size());}
        if(auto* current=find_local_socket(small_id,0)){current->has_write_error=true;current->close(current);}
    });
    auto actual=survivor.second.receive(5);std::printf("socket backlog aggregate_peak=%zu overflow=%d blocks_peak=%zu block_overflow=%d survivor=%d\n",peak,overflow,peak_blocks,block_overflow,survived);
    require(overflow&&peak<=4*1024*1024&&block_overflow&&peak_blocks<=256&&survived&&actual==bytes("alive"),"local socket aggregate exceeded byte/block bound or closed unrelated stream");
}
extern "C" bool vab_test_event_replacement(VabHost*);
extern "C" bool vab_test_pending_device_retry(VabHost*);
extern "C" bool vab_test_control_overflow(VabHost*,uint64_t);
extern "C" bool vab_test_input_stop_wakes(VabHost*, bool);
static void input_stop_wakes(bool cancel) {
    Host h;
    require(vab_test_input_stop_wakes(h.value, cancel),
            cancel ? "cancellation lost the idle writer wakeup" : "reader EOF lost the idle writer wakeup");
    const auto result = h.wait({1}).at(1);
    require(result.status == (cancel ? VAB_CANCELLED : VAB_PROTOCOL_ERROR) && !result.has_exit,
            "native terminal did not preserve cancellation or unexpected EOF");
}
static void event_replacement_admission() {
    Host h("",4096);require(vab_test_event_replacement(h.value),"rejected metadata replacement erased truthful removal or accounting");
    auto removal=h.next(0);require(removal.type==VAB_EVENT_DEVICE&&removal.state==VAB_DEVICE_REMOVED&&removal.generation==1,"retained removal was not delivered");
}
static void shutdown_device_retry() {
    Host h;require(vab_test_pending_device_retry(h.value),"pending device retry setup failed");
    require(vab_host_shutdown(h.value,5000)==VAB_OK,"retry shutdown failed");h.stopped=true;
    auto removal=h.next(0);require(removal.type==VAB_EVENT_DEVICE&&removal.state==VAB_DEVICE_REMOVED,"post-shutdown removal drain failed");
}
static void control_overflow_terminal() {
    Endpoints e;Host h;h.attach(e);auto s=e.accept();online(h,s);auto stream=begin(h,s,"",VAB_SERVICE_ROOT);
    for(;;){auto event=h.next();if(event.operation==stream.operation&&event.type==VAB_EVENT_OPENED)break;}
    bool overflow=false;on_loop([&]{overflow=vab_test_control_overflow(h.value,stream.operation);});
    require(overflow,"owned control queue did not reach aggregate overflow");
    auto terminal=h.wait({stream.operation}).at(stream.operation);
    require(terminal.status==VAB_TRUNCATED&&!terminal.has_exit,"control overflow was reported as successful EOF");e.traps();
}
void usb_kick_inflight();
void usb_close_unstarted();
int main(int argc,char** argv) {
    try {
        require(argc==3,"usage: loopback CASE OWNED_FIXTURE_DIRECTORY");std::string name=argv[1];vab_set_log_callback(nullptr);
        if(name=="abi-selection")selection();else if(name=="shell-stream")shell_stream();else if(name=="upload-eof")upload();else if(name=="cancel-isolation")cancel();
        else if(name=="input-cancel-wakes")input_stop_wakes(true);else if(name=="input-eof-wakes")input_stop_wakes(false);
        else if(name=="auth-signature")signature(argv[2]);else if(name=="auth-unauthorized")unauthorized();else if(name=="missing-shell-v2")missing_shell();else if(name=="reconnect-generation")reconnect();
        else if(name=="legacy-checksum")checksums();else if(name=="control-services")controls();else if(name=="transport-close-io")transport_io(false);else if(name=="transport-write-deadline")transport_io(true);else if(name=="packet-eintr-deadline")packet_eintr_deadline();else if(name=="device-event-budget")device_event_budget();else if(name=="malformed-ack-leak")malformed_ack_leak();else if(name=="packet-backlog-bound")packet_backlog();else if(name=="socket-backlog-bound")socket_backlog();else if(name=="event-replacement-admission")event_replacement_admission();else if(name=="shutdown-device-retry")shutdown_device_retry();else if(name=="control-overflow-terminal")control_overflow_terminal();else if(name.starts_with("shutdown-"))shutdown_io(name);
        else if(name=="usb-kick-inflight")usb_kick_inflight();else if(name=="usb-close-unstarted")usb_close_unstarted();
        else if(name.starts_with("malformed-")||name.starts_with("truncated-")||name=="stls"||name=="packet-deadline")malformed(name);else throw std::runtime_error("unknown scenario");
        std::printf("PASS %s\n",argv[1]);return 0;
    } catch(const std::exception& error){std::fprintf(stderr,"FAIL %s: %s\n",argc>1?argv[1]:"arguments",error.what());return 1;}
}
