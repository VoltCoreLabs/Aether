// Windows-only diagnostic. No untrusted pages, no browser process handles.
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <GL/gl.h>
#include <iostream>
#include <string>
#include <stdexcept>
#include <cstring>
using Microsoft::WRL::ComPtr;

#define CHECK(expr) do { if (!(expr)) throw std::runtime_error(#expr); } while (false)
#define HR(expr) CHECK(SUCCEEDED(expr))

// Resolve only while the matching GL context is current. WGL may return sentinels.
template<class T> T extension(const char* name) {
    auto proc = wglGetProcAddress(name);
    auto address = reinterpret_cast<uintptr_t>(proc);
    if (address <= 3 || address == UINTPTR_MAX) throw std::runtime_error(name);
    static_assert(sizeof(T) == sizeof(proc));
    T result;
    std::memcpy(&result, &proc, sizeof(result));
    return result;
}

struct Device {
    ComPtr<ID3D11Device> gpu;
    ComPtr<ID3D11DeviceContext> queue;
    Device() {
        HR(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
            &gpu, nullptr, &queue));
    }
    ComPtr<ID3D11Texture2D> texture(D3D11_TEXTURE2D_DESC desc) {
        ComPtr<ID3D11Texture2D> tex;
        HR(gpu->CreateTexture2D(&desc, nullptr, &tex));
        return tex;
    }
};

struct GL {
    HWND window{};
    HDC dc{};
    HGLRC context{};
    void init() {
        window = CreateWindowW(L"STATIC",L"",WS_POPUP,0,0,8,8,nullptr,nullptr,nullptr,nullptr);
        CHECK(window);
        dc = GetDC(window);
        CHECK(dc);
        PIXELFORMATDESCRIPTOR desc{};
        desc.nSize = sizeof(desc);
        desc.nVersion = 1;
        desc.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL;
        desc.cColorBits = 32;
        int format = ChoosePixelFormat(dc,&desc);
        CHECK(format && SetPixelFormat(dc,format,&desc));
        context = wglCreateContext(dc);
        CHECK(context && wglMakeCurrent(dc,context));
        std::cerr << "GL: " << glGetString(GL_RENDERER) << std::endl;
    }
    ~GL() {
        wglMakeCurrent(nullptr,nullptr);
        if (context) wglDeleteContext(context);
        if (dc) ReleaseDC(window,dc);
        if (window) DestroyWindow(window);
    }
};

// GL writes a private D3D texture; a GPU copy publishes into a keyed shared texture.
void produce(Device& d, ID3D11Texture2D* shared, D3D11_TEXTURE2D_DESC desc) {
    desc.MiscFlags = 0;
    auto local = d.texture(desc);
    ComPtr<IDXGIKeyedMutex> mutex;
    HR(shared->QueryInterface(IID_PPV_ARGS(&mutex)));
    auto open = extension<HANDLE(WINAPI*)(void*)>("wglDXOpenDeviceNV");
    auto closeDevice = extension<BOOL(WINAPI*)(HANDLE)>("wglDXCloseDeviceNV");
    auto attach = extension<HANDLE(WINAPI*)(HANDLE,void*,GLuint,GLenum,GLenum)>("wglDXRegisterObjectNV");
    auto detach = extension<BOOL(WINAPI*)(HANDLE,HANDLE)>("wglDXUnregisterObjectNV");
    using Access = BOOL(WINAPI*)(HANDLE,GLint,HANDLE*);
    auto lock = extension<Access>("wglDXLockObjectsNV");
    auto unlock = extension<Access>("wglDXUnlockObjectsNV");
    using Gen = void(APIENTRY*)(GLsizei,GLuint*);
    using Bind = void(APIENTRY*)(GLenum,GLuint);
    using Delete = void(APIENTRY*)(GLsizei,const GLuint*);
    constexpr GLenum fb = 0x8D40, rb = 0x8D41;
    GLuint buffer{}, target{};
    extension<Gen>("glGenRenderbuffers")(1,&buffer);
    extension<Gen>("glGenFramebuffers")(1,&target);
    HANDLE device = open(d.gpu.Get());
    CHECK(device);
    HANDLE object = attach(device,local.Get(),buffer,rb,0);
    CHECK(object);
    for (int i=0;i<2;++i) {
        CHECK(lock(device,1,&object));
        extension<Bind>("glBindFramebuffer")(fb,target);
        extension<void(APIENTRY*)(GLenum,GLenum,GLenum,GLuint)>("glFramebufferRenderbuffer")(fb,0x8CE0,rb,buffer);
        auto status = extension<GLenum(APIENTRY*)(GLenum)>("glCheckFramebufferStatus");
        CHECK(status(fb)==0x8CD5);
        glClearColor(i==0 ? 1.f:0.f,i==1 ? 1.f:0.f,0.f,1.f);
        glClear(GL_COLOR_BUFFER_BIT);
        CHECK(glGetError()==GL_NO_ERROR);
        extension<Bind>("glBindFramebuffer")(fb,0);
        CHECK(unlock(device,1,&object));
        CHECK(mutex->AcquireSync(0,5000)==S_OK);
        d.queue->CopyResource(shared,local.Get());
        HR(mutex->ReleaseSync(1));
    }
    CHECK(detach(device,object));
    CHECK(closeDevice(device));
    extension<Delete>("glDeleteFramebuffers")(1,&target);
    extension<Delete>("glDeleteRenderbuffers")(1,&buffer);
}

void consume(Device& d,HANDLE handle) {
    ComPtr<ID3D11Texture2D> shared;
    HR(d.gpu->OpenSharedResource(handle,IID_PPV_ARGS(&shared)));
    ComPtr<IDXGIKeyedMutex> mutex;
    HR(shared.As(&mutex));
    D3D11_TEXTURE2D_DESC desc{};
    shared->GetDesc(&desc);
    CHECK(desc.Format==DXGI_FORMAT_B8G8R8A8_UNORM);
    CHECK((desc.Width==320 && desc.Height==180)||(desc.Width==640 && desc.Height==360));
    ComPtr<ID3D11ShaderResourceView> view;
    HR(d.gpu->CreateShaderResourceView(shared.Get(),nullptr,&view));
    // Read one pixel for the test only, never send a CPU frame over IPC.
    auto sample = desc;
    sample.Width=sample.Height=1;
    sample.Usage=D3D11_USAGE_STAGING;
    sample.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    sample.BindFlags=sample.MiscFlags=0;
    auto pixel=d.texture(sample);
    const UINT x=desc.Width/2,y=desc.Height/2;
    D3D11_BOX box{x,y,0,x+1,y+1,1};
    for(int i=0;i<2;++i) {
        CHECK(mutex->AcquireSync(1,5000)==S_OK);
        d.queue->CopySubresourceRegion(pixel.Get(),0,0,0,0,shared.Get(),0,&box);
        HR(mutex->ReleaseSync(0));
        D3D11_MAPPED_SUBRESOURCE map{};
        HR(d.queue->Map(pixel.Get(),0,D3D11_MAP_READ,0,&map));
        UINT color{};
        std::memcpy(&color,map.pData,sizeof(color));
        d.queue->Unmap(pixel.Get(),0);
        CHECK(color==(i==0 ? 0xffff0000u:0xff00ff00u));
        std::cout << desc.Width << "x" << desc.Height << (i==0?" red":" green") << std::endl;
    }
}

int wmain(int argc,wchar_t** argv) try {
    Device d;
    if(argc==2){
        consume(d,reinterpret_cast<HANDLE>(std::stoull(argv[1])));
        return 0;
    }
    GL gl;
    gl.init();
    for(UINT scale : {1u,2u}){
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width=320*scale;
        desc.Height=180*scale;
        desc.ArraySize=desc.MipLevels=desc.SampleDesc.Count=1;
        desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        desc.MiscFlags=D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        auto shared=d.texture(desc);
        ComPtr<IDXGIResource> resource;
        HR(shared.As(&resource));
        HANDLE token{};
        // Legacy DXGI tokens are owned by the resource, not CloseHandle.
        HR(resource->GetSharedHandle(&token));
        wchar_t path[MAX_PATH]{};
        DWORD length=GetModuleFileNameW(nullptr,path,MAX_PATH);
        CHECK(length && length<MAX_PATH);
        std::wstring cmd=std::wstring(L"\"")+path+L"\" "+std::to_wstring(reinterpret_cast<uintptr_t>(token));
        STARTUPINFOW startup{};
        startup.cb=sizeof(startup);
        PROCESS_INFORMATION child{};
        CHECK(CreateProcessW(path,cmd.data(),nullptr,nullptr,FALSE,0,nullptr,nullptr,&startup,&child));
        CloseHandle(child.hThread);
        try{
            produce(d,shared.Get(),desc);
            CHECK(WaitForSingleObject(child.hProcess,10000)==WAIT_OBJECT_0);
            DWORD code{};
            CHECK(GetExitCodeProcess(child.hProcess,&code) && code==0);
        }catch(...){
            // The child can be blocked waiting for the producer's keyed mutex.
            // Do not leave an orphaned probe behind on producer errors or timeout.
            TerminateProcess(child.hProcess,1);
            WaitForSingleObject(child.hProcess,INFINITE);
            CloseHandle(child.hProcess);
            throw;
        }
        CloseHandle(child.hProcess);
    }
    return 0;
}catch(const std::exception& e){
    std::cerr << "Interop failed: " << e.what() << std::endl;
    return 1;
}
