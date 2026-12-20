#include "bridge.h"

#include <api/task_queue/task_queue_factory.h>
#include <modules/audio_device/include/audio_device.h>
#include <tgcalls/v2/InstanceV2ReferenceImpl.h>

#if defined(_WIN32)
#include <modules/audio_device/include/audio_device_factory.h>
#include <rtc_base/win/scoped_com_initializer.h>
#endif

#include <array>
#include <condition_variable>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

namespace {
#if defined(_WIN32)
thread_local std::unique_ptr<webrtc::ScopedCOMInitializer> com_initializer;
#endif

std::string str(const std::uint8_t *data, std::size_t size) {
    return std::string(reinterpret_cast<const char *>(data), size);
}

struct Bridge {
    tg_event_callback callback;
    void *context;
    std::unique_ptr<tgcalls::Instance> instance;
    std::vector<tgcalls::Endpoint> endpoints;
    std::vector<tgcalls::RtcServer> servers;
    std::mutex mutex;
    bool stopped = false;

    void emit(int kind, const std::uint8_t *data = nullptr, std::size_t size = 0, int state = 0, float level = 0) {
        if (callback) callback(context, kind, data, size, state, level);
    }
};

int state_code(tgcalls::State state) {
    switch (state) {
    case tgcalls::State::WaitInit: return 0;
    case tgcalls::State::WaitInitAck: return 1;
    case tgcalls::State::Established: return 2;
    case tgcalls::State::Failed: return 3;
    case tgcalls::State::Reconnecting: return 4;
    }
    return 3;
}
} // namespace

extern "C" void *tg_engine_create(tg_event_callback callback, void *context) {
    if (!callback || !context) return nullptr;
    try {
        auto bridge = std::make_unique<Bridge>();
        bridge->callback = callback;
        bridge->context = context;
        return bridge.release();
    } catch (...) {
        return nullptr;
    }
}

extern "C" int tg_engine_add_endpoint(void *handle, std::int64_t id, const std::uint8_t *ipv4, std::size_t ipv4_len,
                                       const std::uint8_t *ipv6, std::size_t ipv6_len, std::uint16_t port,
                                       int kind, const std::uint8_t *tag) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || bridge->instance || !tag || kind < 0 || kind > 3) return -1;
    tgcalls::Endpoint endpoint;
    endpoint.endpointId = id;
    endpoint.host.ipv4 = str(ipv4, ipv4_len);
    endpoint.host.ipv6 = str(ipv6, ipv6_len);
    endpoint.port = port;
    endpoint.type = static_cast<tgcalls::EndpointType>(kind);
    std::memcpy(endpoint.peerTag, tag, sizeof(endpoint.peerTag));
    bridge->endpoints.push_back(std::move(endpoint));
    return 0;
}

extern "C" int tg_engine_add_rtc_server(void *handle, const std::uint8_t *host, std::size_t host_len, std::uint16_t port,
                                         const std::uint8_t *user, std::size_t user_len,
                                         const std::uint8_t *password, std::size_t password_len, bool turn, bool tcp) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || bridge->instance) return -1;
    tgcalls::RtcServer server;
    server.host = str(host, host_len);
    server.port = port;
    server.login = str(user, user_len);
    server.password = str(password, password_len);
    server.isTurn = turn;
    server.isTcp = tcp;
    bridge->servers.push_back(std::move(server));
    return 0;
}

extern "C" int tg_engine_start(void *handle, const std::uint8_t *key, bool outgoing, bool enable_p2p,
                                const std::uint8_t *version, std::size_t version_len) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || bridge->instance || !key || !version || version_len == 0) return -1;
    try {
        auto key_bytes = std::make_shared<std::array<std::uint8_t, tgcalls::EncryptionKey::kSize>>();
        std::memcpy(key_bytes->data(), key, key_bytes->size());
        tgcalls::Descriptor descriptor{
            .version = str(version, version_len),
            .encryptionKey = tgcalls::EncryptionKey(key_bytes, outgoing),
        };
        descriptor.endpoints = std::move(bridge->endpoints);
        descriptor.rtcServers = std::move(bridge->servers);
        descriptor.config.enableP2P = enable_p2p;
        descriptor.config.allowTCP = true;
        descriptor.initialNetworkType = tgcalls::NetworkType::Ethernet;
        descriptor.createAudioDeviceModule = [](webrtc::TaskQueueFactory *factory) {
#if defined(_WIN32)
            if (!com_initializer) {
                com_initializer = std::make_unique<webrtc::ScopedCOMInitializer>(webrtc::ScopedCOMInitializer::kMTA);
            }
            if (!com_initializer->Succeeded()) return rtc::scoped_refptr<webrtc::AudioDeviceModule>();
            return webrtc::CreateWindowsCoreAudioAudioDeviceModule(factory);
#else
            return webrtc::AudioDeviceModule::Create(webrtc::AudioDeviceModule::kLinuxAlsaAudio, factory);
#endif
        };
        descriptor.stateUpdated = [bridge](tgcalls::State state) { bridge->emit(0, nullptr, 0, state_code(state)); };
        descriptor.audioLevelUpdated = [bridge](float level) { bridge->emit(2, nullptr, 0, 0, level); };
        descriptor.signalingDataEmitted = [bridge](const std::vector<std::uint8_t> &data) {
            bridge->emit(1, data.data(), data.size());
        };
        bridge->instance = std::make_unique<tgcalls::InstanceV2ReferenceImpl>(std::move(descriptor));
        bridge->stopped = false;
        return 0;
    } catch (...) {
        return -4;
    }
}

extern "C" int tg_engine_signaling(void *handle, const std::uint8_t *data, std::size_t len) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || !bridge->instance || (!data && len)) return -1;
    std::vector<std::uint8_t> frame;
    if (len) frame.assign(data, data + len);
    bridge->instance->receiveSignalingData(frame);
    return 0;
}

extern "C" int tg_engine_mute(void *handle, bool muted) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || !bridge->instance) return -1;
    bridge->instance->setMuteMicrophone(muted);
    return 0;
}

extern "C" void tg_engine_stop(void *handle) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge || !bridge->instance || bridge->stopped) return;
    std::mutex mutex;
    std::condition_variable condition;
    bool done = false;
    bridge->instance->stop([&](tgcalls::FinalState) {
        std::lock_guard lock(mutex);
        done = true;
        condition.notify_one();
    });
    std::unique_lock lock(mutex);
    condition.wait(lock, [&] { return done; });
    bridge->stopped = true;
    bridge->instance.reset();
}

extern "C" void tg_engine_destroy(void *handle) {
    auto *bridge = static_cast<Bridge *>(handle);
    if (!bridge) return;
    tg_engine_stop(bridge);
    delete bridge;
}
