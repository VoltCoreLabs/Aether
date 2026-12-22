// Windows G3 test-only OS-role qualification. No existing profile, site or external service.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
#include <userenv.h>
#include <objbase.h>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <limits>
#include <memory>
#include <string>
#include <utility>
#include <vector>

namespace {
struct Failure { const char* stage; DWORD code; };
struct ChildReapUnconfirmed {};
[[noreturn]] void fail(const char* stage, DWORD code = GetLastError()) { throw Failure{stage, code}; }
void check(BOOL ok, const char* stage) { if (!ok) fail(stage); }
void hr(HRESULT value, const char* stage) { if (value != S_OK) fail(stage, static_cast<DWORD>(value)); }

class Handle {
public:
    explicit Handle(HANDLE value = nullptr) : h(value) {}
    ~Handle() { reset(); }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    HANDLE get() const { return h; }
    void reset(HANDLE value = nullptr) {
        if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h);
        h = value;
    }
private:
    HANDLE h;
};

class Socket {
public:
    Socket() : s(socket(AF_INET, SOCK_STREAM, IPPROTO_TCP)) {
        if (s == INVALID_SOCKET) fail("socket", WSAGetLastError());
    }
    explicit Socket(SOCKET value) : s(value) {}
    ~Socket() { closesocket(s); }
    Socket(const Socket&) = delete;
    Socket& operator=(const Socket&) = delete;
    SOCKET s;
};
class Winsock {
public:
    Winsock() { WSADATA data{}; const int error = WSAStartup(MAKEWORD(2, 2), &data);
        if (error) fail("winsock", error); }
    ~Winsock() { WSACleanup(); }
};

std::wstring checked_env(const wchar_t* name) {
    wchar_t text[32768];
    const DWORD n = GetEnvironmentVariableW(name, text, ARRAYSIZE(text));
    if (!n || n >= ARRAYSIZE(text)) fail("environment");
    return std::wstring(text, n);
}
std::wstring this_exe() {
    wchar_t path[32768];
    const DWORD n = GetModuleFileNameW(nullptr, path, ARRAYSIZE(path));
    if (!n || n >= ARRAYSIZE(path)) fail("module path");
    return std::wstring(path, n);
}
std::wstring id() {
    GUID v{}; hr(CoCreateGuid(&v), "unique id");
    wchar_t b[39]{}; check(StringFromGUID2(v, b, ARRAYSIZE(b)) == 39, "GUID");
    return std::wstring(b + 1, 36);
}
struct LocalFreeFn { void operator()(void* p) const { if (p) LocalFree(p); } };
using LocalMem = std::unique_ptr<void, LocalFreeFn>;
std::wstring sid_text(PSID sid) {
    PWSTR s = nullptr; check(ConvertSidToStringSidW(sid, &s), "SID text");
    LocalMem owner(s); return s;
}
// Fixed-size token information classes take their actual SDK structures. For
// variable-size classes, make a single capped query: a failed zero-byte probe
// is not required to return one particular Windows error.
template<class T> T fixed_token(HANDLE h, TOKEN_INFORMATION_CLASS what, const char* stage) {
    T value{}; DWORD actual = 0;
    check(GetTokenInformation(h, what, &value, sizeof(value), &actual), stage);
    if (actual != sizeof(value)) fail(stage, ERROR_INVALID_DATA);
    return value;
}
struct TokenData {
    std::vector<BYTE> bytes;
    DWORD length;
    PSID checked_sid(PSID sid, const char* stage) const {
        const auto start = reinterpret_cast<uintptr_t>(bytes.data()), p = reinterpret_cast<uintptr_t>(sid);
        // A SID header precedes the optional DWORD subauthorities.
        constexpr DWORD header = sizeof(SID) - sizeof(DWORD);
        if (!sid || p < start || p - start > length || length - (p - start) < header)
            fail(stage, ERROR_INVALID_SID);
        const auto room = length - (p - start);
        const auto count = *GetSidSubAuthorityCount(sid);
        if (GetSidLengthRequired(count) > room || !IsValidSid(sid)) fail(stage, ERROR_INVALID_SID);
        return sid;
    }
};
TokenData variable_token(HANDLE h, TOKEN_INFORMATION_CLASS what, DWORD minimum, const char* stage) {
    constexpr DWORD limit = 65536;
    TokenData result{std::vector<BYTE>(limit), 0};
    check(GetTokenInformation(h, what, result.bytes.data(), limit, &result.length), stage);
    if (result.length < minimum || result.length > limit) fail(stage, ERROR_INVALID_DATA);
    return result;
}
Handle process_token(HANDLE process) {
    HANDLE value = nullptr; check(OpenProcessToken(process, TOKEN_QUERY, &value), "open token");
    return Handle(value);
}
bool child_role(HANDLE process, PSID expected = nullptr) {
    auto t = process_token(process);
    if (!fixed_token<DWORD>(t.get(), TokenIsAppContainer, "appcontainer token flag")) return false;
    auto sid = variable_token(t.get(), TokenAppContainerSid, sizeof(TOKEN_APPCONTAINER_INFORMATION),
                              "appcontainer token SID");
    auto actual = sid.checked_sid(reinterpret_cast<const TOKEN_APPCONTAINER_INFORMATION*>(sid.bytes.data())->TokenAppContainer,
                                  "appcontainer SID range");
    auto caps = variable_token(t.get(), TokenCapabilities, sizeof(DWORD), "token capabilities");
    return (!expected || EqualSid(expected, actual)) &&
        reinterpret_cast<const TOKEN_GROUPS*>(caps.bytes.data())->GroupCount == 0;
}

struct Descriptor {
    LocalMem owner;
    SECURITY_ATTRIBUTES sa{};
    explicit Descriptor(const std::wstring& acl) {
        PSECURITY_DESCRIPTOR p = nullptr;
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(), SDDL_REVISION_1, &p, nullptr), "test ACL");
        owner.reset(p); sa = {sizeof(sa), p, FALSE};
    }
    void apply_to_owned_copy(const std::wstring& path) const {
        BOOL present{}, def{}; PACL dacl = nullptr;
        check(GetSecurityDescriptorDacl(owner.get(), &present, &dacl, &def), "test DACL");
        if (!present || !dacl) fail("invalid test DACL", ERROR_INVALID_ACL);
        const DWORD error = SetNamedSecurityInfoW(const_cast<LPWSTR>(path.c_str()), SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, nullptr, nullptr, dacl, nullptr);
        if (error) fail("set owned executable ACL", error);
    }
};
class Profile {
public:
    const std::wstring name;
    PSID sid = nullptr;
    explicit Profile(std::wstring n) : name(std::move(n)) {
        // A collision or partial error never gives this harness ownership of an existing profile.
        hr(CreateAppContainerProfile(name.c_str(), L"Aether CI role", L"Disposable CI fixture", nullptr, 0, &sid), "create unique profile");
        owned = true;
    }
    ~Profile() { if (owned && !attempted) (void)close(); if (sid) FreeSid(sid); }
    Profile(const Profile&) = delete;
    Profile& operator=(const Profile&) = delete;
    // Do not touch the live child's profile if its exit could not be confirmed.
    void defer_to_disposable_vm() { owned = false; }
    bool close() {
        if (!owned) return true;
        attempted = true;
        const HRESULT first = DeleteAppContainerProfile(name.c_str());
        // Userenv documents retrying an incomplete deletion. Never try other names.
        if (first != S_OK && DeleteAppContainerProfile(name.c_str()) != S_OK) return false;
        owned = false; return true;
    }
private:
    bool owned = false, attempted = false;
};
class Stage {
public:
    const std::wstring dir, exe, sentinel;
    bool copied = false, seeded = false;
    Stage(const std::wstring& d, SECURITY_ATTRIBUTES* sa)
        : dir(d), exe(d + L"\\role-child.exe"), sentinel(d + L"\\denied.fixture") {
        // CREATE_NEW directory, never reuse or modify an existing directory.
        check(CreateDirectoryW(d.c_str(), sa), "create unique stage");
    }
    ~Stage() { if (managed) (void)close(); }
    Stage(const Stage&) = delete;
    Stage& operator=(const Stage&) = delete;
    void defer_to_disposable_vm() { managed = false; }
    bool close() {
        if (seeded && DeleteFileW(sentinel.c_str())) seeded = false;
        if (copied && DeleteFileW(exe.c_str())) copied = false;
        if (!seeded && !copied && open && RemoveDirectoryW(dir.c_str())) open = false;
        return !open;
    }
private:
    bool open = true, managed = true;
};

class Attributes {
public:
    Attributes() {
        SIZE_T n = 0; InitializeProcThreadAttributeList(nullptr, 3, 0, &n);
        if (!n || n > 65536) fail("attribute size");
        bytes.resize(n); list = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(bytes.data());
        check(InitializeProcThreadAttributeList(list, 3, 0, &n), "initialize attribute list");
    }
    ~Attributes() { DeleteProcThreadAttributeList(list); }
    Attributes(const Attributes&) = delete;
    Attributes& operator=(const Attributes&) = delete;
    void add(DWORD_PTR key, void* value, SIZE_T length) {
        check(UpdateProcThreadAttribute(list, 0, key, value, length, nullptr, nullptr), "child attributes");
    }
    LPPROC_THREAD_ATTRIBUTE_LIST list{};
private:
    std::vector<BYTE> bytes;
};
sockaddr_in local_address(unsigned short port) {
    sockaddr_in v{}; v.sin_family = AF_INET;
    v.sin_addr.s_addr = htonl(INADDR_LOOPBACK); v.sin_port = htons(port);
    return v;
}
unsigned short server_port(Socket& server) {
    auto addr = local_address(0);
    if (bind(server.s, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) ||
        listen(server.s, 2)) fail("owned loopback listener", WSAGetLastError());
    int n = sizeof(addr);
    if (getsockname(server.s, reinterpret_cast<sockaddr*>(&addr), &n) ||
        n != static_cast<int>(sizeof(addr)) || !addr.sin_port) fail("listener port", WSAGetLastError());
    Socket client;
    if (connect(client.s, reinterpret_cast<sockaddr*>(&addr), sizeof(addr))) fail("parent loopback control", WSAGetLastError());
    auto peer = accept(server.s, nullptr, nullptr);
    if (peer == INVALID_SOCKET) fail("parent accept", WSAGetLastError());
    closesocket(peer); return ntohs(addr.sin_port);
}
int finite_connect(SOCKET socket, sockaddr_in& addr) {
    u_long nonblocking = 1;
    if (ioctlsocket(socket, FIONBIO, &nonblocking)) fail("set nonblocking test socket", WSAGetLastError());
    if (!connect(socket, reinterpret_cast<sockaddr*>(&addr), sizeof(addr))) return 0;
    int error = WSAGetLastError();
    if (error != WSAEWOULDBLOCK && error != WSAEINPROGRESS && error != WSAEALREADY) return error;
    fd_set written{}, failed{};
    FD_ZERO(&written); FD_SET(socket, &written);
    FD_ZERO(&failed); FD_SET(socket, &failed);
    timeval one_second{1, 0};
    const int ready = select(0, nullptr, &written, &failed, &one_second);
    if (ready == SOCKET_ERROR) fail("wait for test socket", WSAGetLastError());
    if (!ready) return WSAETIMEDOUT; // Lack of completion is not an access denial.
    if (!FD_ISSET(socket, &written) && !FD_ISSET(socket, &failed)) fail("test socket readiness", ERROR_INVALID_DATA);
    int n = sizeof(error);
    if (getsockopt(socket, SOL_SOCKET, SO_ERROR, reinterpret_cast<char*>(&error), &n) == SOCKET_ERROR)
        fail("get test connection result", WSAGetLastError());
    if (n != sizeof(error)) fail("test connection result length", ERROR_INVALID_DATA);
    return error;
}
void write_exact(HANDLE to, const void* data, DWORD size) {
    DWORD n = 0; check(WriteFile(to, data, size, &n, nullptr) && n == size, "bounded write");
}
void read_exact(HANDLE from, void* data, DWORD size) {
    DWORD n = 0; check(ReadFile(from, data, size, &n, nullptr) && n == size, "bounded read");
}
enum class NetStage : DWORD { socket_create = 1, loopback_connect = 2 };
struct Reply { GUID challenge; DWORD file_error; int net_error; NetStage net_stage; };
static_assert(sizeof(Reply) == 28);
unsigned long long decimal(const wchar_t* s) {
    if (!s || !*s) fail("invalid numeric argument", ERROR_INVALID_PARAMETER);
    unsigned long long value = 0;
    for (; *s; ++s) {
        if (*s < L'0' || *s > L'9') fail("invalid numeric argument", ERROR_INVALID_PARAMETER);
        unsigned digit = *s - L'0';
        if (value > (std::numeric_limits<unsigned long long>::max() - digit) / 10) fail("numeric overflow", ERROR_INVALID_PARAMETER);
        value = value * 10 + digit;
    }
    return value;
}
// No console, additional channel or raw child error is exposed. Known phase
// and error-kind pairs are the only diagnostics carried out by the exit code.
enum class ChildStep : DWORD {
    self_token = 1, stdio, arguments, channel_type, challenge, sentinel_path, winsock, reply,
};
enum class ChildError : DWORD {
    denied = 1, invalid_handle, length, invalid_data, invalid_sid, closed_pipe, other,
};
constexpr DWORD exit_tag = 0x4A00;
constexpr DWORD child_exit(ChildStep step, ChildError error) {
    return exit_tag | (static_cast<DWORD>(step) << 4) | static_cast<DWORD>(error);
}
ChildError child_error(DWORD code) {
    switch (code) {
        case ERROR_ACCESS_DENIED: case WSAEACCES: return ChildError::denied;
        case ERROR_INVALID_HANDLE: return ChildError::invalid_handle;
        case ERROR_BAD_LENGTH: case ERROR_INSUFFICIENT_BUFFER: return ChildError::length;
        case ERROR_INVALID_DATA: case ERROR_INVALID_PARAMETER: return ChildError::invalid_data;
        case ERROR_INVALID_SID: return ChildError::invalid_sid;
        case ERROR_BROKEN_PIPE: case ERROR_NO_DATA: return ChildError::closed_pipe;
        default: return ChildError::other;
    }
}
const char* child_step_label(ChildStep step) {
    switch (step) {
        case ChildStep::self_token: return "self_token";
        case ChildStep::stdio: return "stdio";
        case ChildStep::arguments: return "arguments";
        case ChildStep::channel_type: return "channel_type";
        case ChildStep::challenge: return "challenge";
        case ChildStep::sentinel_path: return "sentinel_path";
        case ChildStep::winsock: return "winsock";
        case ChildStep::reply: return "reply";
    }
    return nullptr;
}
const char* child_error_label(ChildError code) {
    switch (code) {
        case ChildError::denied: return "denied";
        case ChildError::invalid_handle: return "invalid_handle";
        case ChildError::length: return "length";
        case ChildError::invalid_data: return "invalid_data";
        case ChildError::invalid_sid: return "invalid_sid";
        case ChildError::closed_pipe: return "closed_pipe";
        case ChildError::other: return "other";
    }
    return nullptr;
}
void report_child_failure(DWORD code) {
    const auto step = static_cast<ChildStep>((code >> 4) & 0xF);
    const auto kind = static_cast<ChildError>(code & 0xF);
    const auto* sl = child_step_label(step);
    const auto* el = child_error_label(kind);
    // Unknown or unrelated return values are not interpreted as diagnostics.
    if (sl && el && code == child_exit(step, kind))
        std::printf("contained-child failure_phase=%s error_class=%s\n", sl, el);
    else std::puts("contained-child failure_phase=unknown error_class=unknown");
}
static_assert(child_exit(ChildStep::self_token,ChildError::denied) != 0 &&
              child_exit(ChildStep::reply,ChildError::other) < 0x8000);
int child_checked(const wchar_t* pipe_arg, const wchar_t* port_arg, ChildStep& step) {
    if (!child_role(GetCurrentProcess())) fail("uncontained child", ERROR_ACCESS_DENIED);
    step = ChildStep::stdio;
    for (DWORD id : {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE}) {
        HANDLE stdio = GetStdHandle(id); DWORD flags = 0;
        if (stdio && stdio != INVALID_HANDLE_VALUE && GetHandleInformation(stdio, &flags))
            fail("unexpected inherited standard handle", ERROR_INVALID_HANDLE);
    }
    step = ChildStep::arguments;
    const auto raw = decimal(pipe_arg), port = decimal(port_arg);
    if (!raw || !port || port > 65535) fail("invalid challenge endpoint", ERROR_INVALID_PARAMETER);
    Handle channel(reinterpret_cast<HANDLE>(static_cast<uintptr_t>(raw)));
    step = ChildStep::channel_type;
    if (GetFileType(channel.get()) != FILE_TYPE_PIPE) fail("expected private pipe", ERROR_INVALID_HANDLE);
    step = ChildStep::challenge;
    Reply reply{}; read_exact(channel.get(), &reply.challenge, sizeof(GUID));
    step = ChildStep::sentinel_path;
    const auto exe = this_exe(); const auto base = exe.find_last_of(L"\\/");
    if (base == std::wstring::npos) fail("owned child path", ERROR_INVALID_NAME);
    const auto fixture = exe.substr(0, base + 1) + L"denied.fixture";
    Handle f(CreateFileW(fixture.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr));
    reply.file_error = f.get() == INVALID_HANDLE_VALUE ? GetLastError() : ERROR_SUCCESS;
    step = ChildStep::winsock;
    Winsock w; auto addr = local_address(static_cast<unsigned short>(port));
    SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (s == INVALID_SOCKET) { reply.net_error = WSAGetLastError(); reply.net_stage = NetStage::socket_create; }
    else {
        reply.net_stage = NetStage::loopback_connect;
        Socket owner(s);
        reply.net_error = finite_connect(s, addr);
    }
    step = ChildStep::reply;
    write_exact(channel.get(), &reply, sizeof(reply)); return 0;
}
int child(const wchar_t* pipe_arg, const wchar_t* port_arg) {
    auto step = ChildStep::self_token;
    try { return child_checked(pipe_arg, port_arg, step); }
    catch (const Failure& error) { return static_cast<int>(child_exit(step, child_error(error.code))); }
    catch (...) { return static_cast<int>(child_exit(step, ChildError::other)); }
}
void run_child(const Stage& stage, const Profile& profile, Descriptor& owner_acl, unsigned short port,
               const std::wstring& run_id) {
    std::wstring pipe_name = L"\\\\.\\pipe\\LOCAL\\aether-g3-" + run_id;
    Handle server(CreateNamedPipeW(pipe_name.c_str(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 512, 512, 0, &owner_acl.sa));
    if (server.get() == INVALID_HANDLE_VALUE) fail("create owned duplex pipe");
    SECURITY_ATTRIBUTES inheritable{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
    Handle client(CreateFileW(pipe_name.c_str(), GENERIC_READ | GENERIC_WRITE, 0,
        &inheritable, OPEN_EXISTING, FILE_FLAG_WRITE_THROUGH, nullptr));
    if (client.get() == INVALID_HANDLE_VALUE) fail("open owned duplex pipe");
    if (!ConnectNamedPipe(server.get(), nullptr) && GetLastError() != ERROR_PIPE_CONNECTED) fail("connect owned pipe");

    Handle job(CreateJobObjectW(nullptr, nullptr));
    if (!job.get()) fail("create child job");
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION lim{};
    lim.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    lim.BasicLimitInformation.ActiveProcessLimit = 1;
    check(SetInformationJobObject(job.get(), JobObjectExtendedLimitInformation, &lim, sizeof(lim)), "restrict child job");
    Attributes attrs;
    HANDLE allowed = client.get(), owner_job = job.get();
    SECURITY_CAPABILITIES caps{}; caps.AppContainerSid = profile.sid;
    attrs.add(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &caps, sizeof(caps));
    attrs.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &allowed, sizeof(allowed));
    // Atomic at process creation: even an interrupt before ResumeThread cannot orphan the child.
    attrs.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &owner_job, sizeof(owner_job));
    STARTUPINFOEXW si{}; si.StartupInfo.cb = sizeof(si); si.lpAttributeList = attrs.list;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES; // All three null; the private handle is not stdio.
    PROCESS_INFORMATION pi{};
    // No parent environment (tokens, credentials, proxy settings) is inherited.
    // The AppContainer launch path also needs LocalAppData. Resolve it for
    // this newly created SID, rather than copying the runner user's directory.
    PWSTR folder = nullptr;
    hr(GetAppContainerFolderPath(sid_text(profile.sid).c_str(), &folder), "owned profile folder");
    const std::unique_ptr<wchar_t, decltype(&CoTaskMemFree)> folder_owner(folder, &CoTaskMemFree);
    if (!folder || !*folder) fail("owned profile folder", ERROR_INVALID_DATA);
    const auto attributes = GetFileAttributesW(folder);
    if (attributes == INVALID_FILE_ATTRIBUTES || !(attributes & FILE_ATTRIBUTE_DIRECTORY))
        fail("owned profile directory", ERROR_PATH_NOT_FOUND);
    // Sorted, double-NUL-terminated Unicode block. No PATH, credentials or proxy variables.
    std::wstring env = std::wstring(L"LOCALAPPDATA=") + folder; env.push_back(0);
    env += L"SystemRoot=" + checked_env(L"SystemRoot"); env.append(2, 0);
    std::wstring cmd = L"\""+stage.exe+L"\" --child "+std::to_wstring(reinterpret_cast<uintptr_t>(allowed))+L" "+std::to_wstring(port);
    check(CreateProcessW(stage.exe.c_str(), cmd.data(), nullptr, nullptr, TRUE, EXTENDED_STARTUPINFO_PRESENT |
        CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED, env.data(), stage.dir.c_str(),
        &si.StartupInfo, &pi), "create contained child");
    Handle process(pi.hProcess), thread(pi.hThread);
    try {
        client.reset(); BOOL member = FALSE;
        check(IsProcessInJob(process.get(), job.get(), &member) && member, "child job identity");
        if (!child_role(process.get(), profile.sid)) fail("child token mismatch", ERROR_ACCESS_DENIED);
        GUID nonce{}; hr(CoCreateGuid(&nonce), "channel challenge");
        const auto started = GetTickCount64();
        write_exact(server.get(), &nonce, sizeof(nonce));
        if (ResumeThread(thread.get()) == static_cast<DWORD>(-1)) fail("resume contained child");
        // A synchronous child write must not be left waiting for a parent that
        // is itself waiting for the writer to exit. There is one reader and
        // one small message. Keep the existing ten-second total child budget.
        Reply reply{}; bool received = false;
        auto remaining = [&]() -> DWORD {
            const auto elapsed = GetTickCount64() - started;
            if (elapsed >= 10000) {
                std::puts(received ? "deadline: fixed_reply_seen=true" : "deadline: fixed_reply_seen=false");
                fail("contained child deadline", WAIT_TIMEOUT);
            }
            return static_cast<DWORD>(10000 - elapsed);
        };
        for (;;) {
            (void)remaining();
            const DWORD state = WaitForSingleObject(process.get(), 0);
            if (state != WAIT_OBJECT_0 && state != WAIT_TIMEOUT) fail("child state");
            DWORD available = 0, first_message = 0;
            if (PeekNamedPipe(server.get(), nullptr, 0, nullptr, &available, &first_message)) {
                if (available) {
                    if (received || available != sizeof(reply) || first_message != sizeof(reply))
                        fail("unexpected private response", ERROR_INVALID_DATA);
                    (void)remaining(); // The entire message is queued; there is no competing reader.
                    read_exact(server.get(), &reply, sizeof(reply)); received = true;
                }
            } else {
                const auto e = GetLastError();
                if (e != ERROR_BROKEN_PIPE && e != ERROR_PIPE_NOT_CONNECTED && e != ERROR_NO_DATA)
                    fail("private response state", e);
            }
            const auto left = remaining(); // A late exit or late complete reply is not a pass.
            if (state == WAIT_OBJECT_0) break;
            const auto wait_ms = left < 10 ? left : 10;
            if (WaitForSingleObject(process.get(), wait_ms) == WAIT_FAILED) fail("wait for contained child");
        }
        DWORD code{}; check(GetExitCodeProcess(process.get(), &code), "child exit status");
        if (code != 0) { report_child_failure(code); fail("contained child result", ERROR_PROCESS_ABORTED); }
        if (!received) fail("missing private response", ERROR_INVALID_DATA);
        if (std::memcmp(&reply.challenge, &nonce, sizeof(nonce))) fail("private channel mismatch", ERROR_INVALID_DATA);
        // ENOENT, reset, timeout and missing listener are not evidence of a denied capability.
        if (reply.file_error != ERROR_ACCESS_DENIED) fail("expected synthetic file denial", reply.file_error);
        if (reply.net_error != WSAEACCES) {
            const char* outcome = reply.net_error == WSAETIMEDOUT ? "timeout" :
                reply.net_error == 0 ? "connected" : "other_failure";
            std::printf("contained-child: one_ipc_roundtrip=true file_access_denied=true network_not_proven_denied=%s\n", outcome);
            fail("expected own loopback denial", ERROR_INVALID_DATA);
        }
        const char* denied_at = nullptr;
        switch (reply.net_stage) {
            case NetStage::socket_create: denied_at = "socket_create"; break;
            case NetStage::loopback_connect: denied_at = "loopback_connect"; break;
            default: fail("unrecognized network phase", ERROR_INVALID_DATA);
        }
        std::printf("contained-child: token_appcontainer=true exact_sid=true capabilities=0 one_ipc_roundtrip=true file_access_denied=true network_denied_at=%s\n", denied_at);
    } catch (...) {
        // Only this process is in the one-child job. Do not proceed to profile cleanup before reaping it.
        (void)TerminateJobObject(job.get(), 3); job.reset();
        if (WaitForSingleObject(process.get(), 5000) != WAIT_OBJECT_0) throw ChildReapUnconfirmed{};
        throw;
    }
}
void scenario(Stage& s, const Profile& profile, const std::wstring& run_id,
              Descriptor& allowed, Descriptor& owner_only) {
    // A console PE can be supplied standard handles by Windows itself. Stage the
    // GUI-subsystem link of exactly the same object; it creates no window/console.
    const auto parent = this_exe();
    const auto pos = parent.find_last_of(L"\\/");
    if (pos == std::wstring::npos || parent.substr(pos + 1) != L"role.exe")
        fail("owned launcher name", ERROR_INVALID_NAME);
    const auto child_image = parent.substr(0, pos + 1) + L"role-child.exe";
    check(CopyFileW(child_image.c_str(), s.exe.c_str(), TRUE), "stage owned child executable");
    s.copied = true; allowed.apply_to_owned_copy(s.exe);
    constexpr char marker[] = "AETHER-G3-FIXTURE";
    {
        Handle f(CreateFileW(s.sentinel.c_str(), GENERIC_WRITE, 0, &owner_only.sa,
            CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr));
        if (f.get() == INVALID_HANDLE_VALUE) fail("create synthetic sentinel");
        s.seeded = true; write_exact(f.get(),marker,sizeof(marker));
    }
    {
        Handle f(CreateFileW(s.sentinel.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
            OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr));
        if (f.get() == INVALID_HANDLE_VALUE) fail("parent synthetic file control");
        char read[sizeof(marker)]{}; read_exact(f.get(), read, sizeof(read));
        if (std::memcmp(read, marker, sizeof(read))) fail("parent fixture mismatch", ERROR_INVALID_DATA);
    }
    Winsock w; Socket listener; auto port = server_port(listener);
    run_child(s, profile, owner_only, port, run_id);
}
void hosted_role_probe() {
    // Refuse the owner PC, self-hosted runners and manual script invocations by default.
    if (checked_env(L"GITHUB_ACTIONS") != L"true" || checked_env(L"RUNNER_ENVIRONMENT") != L"github-hosted" ||
        checked_env(L"RUNNER_OS") != L"Windows") fail("disposable hosted runner required", ERROR_ACCESS_DENIED);
    const auto temp = checked_env(L"RUNNER_TEMP");
    auto parent = process_token(GetCurrentProcess());
    const auto user = variable_token(parent.get(), TokenUser, sizeof(TOKEN_USER), "parent token user");
    auto owner = sid_text(user.checked_sid(reinterpret_cast<const TOKEN_USER*>(user.bytes.data())->User.Sid,
                                           "parent SID range"));
    const auto elevation = fixed_token<TOKEN_ELEVATION>(parent.get(), TokenElevation, "parent token elevation");
    std::printf("launcher_elevated=%s (not a child privilege result)\n",
        elevation.TokenIsElevated ? "true" : "false");
    const auto run_id = id();
    Profile profile(L"aether.g3."+run_id);
    bool stage_clean = true;
    try {
        std::wstring owner_sddl = L"D:P(A;;FA;;;SY)(A;;FA;;;" + owner + L")";
        Descriptor owner_only(owner_sddl);
        // Only on the test's new staging directory and new executable, never on a pre-existing OS path.
        Descriptor allowed(owner_sddl + L"(A;;GRGX;;;" + sid_text(profile.sid) + L")");
        Stage stage(temp + L"\\aether-g3-"+run_id, &allowed.sa);
        try { scenario(stage, profile, run_id, allowed, owner_only); }
        catch (const ChildReapUnconfirmed&) {
            // The one-child job is closed, but exit was not observed. Preserve both
            // resources for VM disposal: no destructor should change or delete them.
            stage.defer_to_disposable_vm(); profile.defer_to_disposable_vm();
            throw;
        }
        catch (...) { stage_clean = stage.close(); throw; }
        stage_clean = stage.close();
        if (!stage_clean) fail("owned staging cleanup", ERROR_DIR_NOT_EMPTY);
    } catch (const ChildReapUnconfirmed&) {
        std::puts("child_reap_confirmed=false stage_cleanup=not_attempted profile_delete=not_attempted runner_disposal=unverified");
        throw;
    } catch (...) {
        const bool prof_clean = profile.close();
        std::printf("cleanup_after_failure: staged_files_removed=%s profile_delete_confirmed=%s\n",
            stage_clean ? "true" : "false", prof_clean ? "true" : "false");
        throw;
    }
    if (!profile.close()) fail("unique profile cleanup unconfirmed", ERROR_CANNOT_MAKE);
    std::puts("cleanup: staged_files_removed=true profile_delete_confirmed=true");
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    try {
        if (argc == 4 && std::wstring(argv[1]) == L"--child") return child(argv[2], argv[3]);
        if (argc == 2 && std::wstring(argv[1]) == L"--owned-hosted-role-test") {
            hosted_role_probe(); return 0;
        }
        return 2;
    } catch (const ChildReapUnconfirmed&) {
        return 1;
    } catch (const Failure& error) {
        std::fprintf(stderr, "contained-role failure: %s (%lu)\n", error.stage, error.code);
        return 1;
    } catch (...) {
        std::fputs("contained-role failure: fixture internal error\n", stderr); return 1;
    }
}
