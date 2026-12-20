#include "FakeAudioDeviceModule.h"

#include <tgcalls/v2/InstanceV2ReferenceImpl.h>
#include <tgcalls/StaticThreads.h>
#include <rtc_base/thread.h>

#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <memory>
#include <mutex>
#include <thread>
#include <unistd.h>
#include <vector>

using namespace std::chrono_literals;

namespace {
struct AudioCounts {
    std::atomic<std::uint64_t> recorded{0};
    std::atomic<std::uint64_t> played{0};
    std::atomic<std::uint64_t> non_silent_played{0};
};

class ToneRecorder final : public tgcalls::FakeAudioDeviceModule::Recorder {
public:
    explicit ToneRecorder(std::shared_ptr<AudioCounts> counts) : counts_(std::move(counts)) {}
    tgcalls::AudioFrame Record() override {
        for (std::size_t i = 0; i < samples_.size(); i += 2) {
            auto sample = static_cast<std::int16_t>(7000.0 * std::sin(phase_ * 2.0 * 3.14159265358979323846 / 48.0));
            samples_[i] = sample;
            samples_[i + 1] = sample;
            phase_ = (phase_ + 1) % 48;
        }
        counts_->recorded.fetch_add(1, std::memory_order_relaxed);
        return {.audio_samples = samples_.data(), .num_samples = 480,
                .bytes_per_sample = sizeof(std::int16_t), .num_channels = 2,
                .samples_per_sec = 48000, .elapsed_time_ms = 0, .ntp_time_ms = 0};
    }
private:
    std::shared_ptr<AudioCounts> counts_;
    std::array<std::int16_t, 960> samples_{};
    std::uint64_t phase_ = 0;
};

class CountingRenderer final : public tgcalls::FakeAudioDeviceModule::Renderer {
public:
    explicit CountingRenderer(std::shared_ptr<AudioCounts> counts) : counts_(std::move(counts)) {}
    bool Render(const tgcalls::AudioFrame &frame) override {
        counts_->played.fetch_add(1, std::memory_order_relaxed);
        const auto *samples = static_cast<const std::int16_t *>(frame.audio_samples);
        auto total = frame.num_samples * frame.num_channels;
        for (std::size_t i = 0; i < total; ++i) {
            if (std::abs(static_cast<int>(samples[i])) > 300) {
                counts_->non_silent_played.fetch_add(1, std::memory_order_relaxed);
                break;
            }
        }
        return true;
    }
private:
    std::shared_ptr<AudioCounts> counts_;
};

struct Relay {
    std::mutex mutex;
    std::weak_ptr<tgcalls::Instance> a;
    std::weak_ptr<tgcalls::Instance> b;
    std::vector<std::vector<std::uint8_t>> pending_a;
    std::vector<std::vector<std::uint8_t>> pending_b;

    void emit(bool from_a, const std::vector<std::uint8_t> &data) {
        std::shared_ptr<tgcalls::Instance> target;
        {
            std::lock_guard lock(mutex);
            target = (from_a ? b : a).lock();
            if (!target) {
                (from_a ? pending_a : pending_b).push_back(data);
                return;
            }
        }
        target->receiveSignalingData(data);
    }

    void attach(bool is_a, const std::shared_ptr<tgcalls::Instance> &instance) {
        std::vector<std::vector<std::uint8_t>> pending;
        std::shared_ptr<tgcalls::Instance> target;
        {
            std::lock_guard lock(mutex);
            (is_a ? a : b) = instance;
            auto &queue = is_a ? pending_b : pending_a;
            pending.swap(queue);
            target = instance;
        }
        for (const auto &data : pending) target->receiveSignalingData(data);
    }
};

std::shared_ptr<tgcalls::Instance> make_instance(
    bool outgoing, bool is_a, const std::shared_ptr<Relay> &relay,
    const std::shared_ptr<AudioCounts> &counts) {
    std::array<std::uint8_t, tgcalls::EncryptionKey::kSize> key{};
    for (std::size_t i = 0; i < key.size(); ++i) key[i] = static_cast<std::uint8_t>(i);
    auto key_data = std::make_shared<const std::array<std::uint8_t, tgcalls::EncryptionKey::kSize>>(key);
    auto recorder = std::make_shared<ToneRecorder>(counts);
    auto renderer = std::make_shared<CountingRenderer>(counts);
    tgcalls::Descriptor descriptor{
        .version = "10.0.0",
        .encryptionKey = tgcalls::EncryptionKey(key_data, outgoing),
    };
    descriptor.config.enableP2P = true;
    descriptor.config.initializationTimeout = 12.0;
    descriptor.config.receiveTimeout = 12.0;
    descriptor.initialNetworkType = tgcalls::NetworkType::Ethernet;
    descriptor.createAudioDeviceModule = tgcalls::FakeAudioDeviceModule::Creator(
        renderer, recorder,
        tgcalls::FakeAudioDeviceModule::Options{.samples_per_sec = 48000, .num_channels = 2});
    descriptor.signalingDataEmitted = [relay, is_a](const auto &data) { relay->emit(is_a, data); };
    descriptor.stateUpdated = [is_a](tgcalls::State state) {
        std::fprintf(stderr, "peer-%c state %d\n", is_a ? 'A' : 'B', static_cast<int>(state));
    };
    return std::make_shared<tgcalls::InstanceV2ReferenceImpl>(std::move(descriptor));
}
} // namespace

int main() {
    auto relay = std::make_shared<Relay>();
    auto a_counts = std::make_shared<AudioCounts>();
    auto b_counts = std::make_shared<AudioCounts>();
    auto a = make_instance(true, true, relay, a_counts);
    auto b = make_instance(false, false, relay, b_counts);
    relay->attach(true, a);
    relay->attach(false, b);

    auto deadline = std::chrono::steady_clock::now() + 18s;
    while (std::chrono::steady_clock::now() < deadline &&
           (a_counts->non_silent_played.load() < 5 || b_counts->non_silent_played.load() < 5)) {
        std::this_thread::sleep_for(50ms);
    }
    auto a_in = a_counts->recorded.load();
    auto a_out = a_counts->non_silent_played.load();
    auto b_in = b_counts->recorded.load();
    auto b_out = b_counts->non_silent_played.load();
    std::printf("A synthetic capture frames=%llu; non-silent received/playout frames=%llu\n",
                static_cast<unsigned long long>(a_in), static_cast<unsigned long long>(a_out));
    std::printf("B synthetic capture frames=%llu; non-silent received/playout frames=%llu\n",
                static_cast<unsigned long long>(b_in), static_cast<unsigned long long>(b_out));

    std::mutex stop_mutex;
    std::condition_variable stop_cv;
    int stopped = 0;
    auto on_stop = [&] {
        std::lock_guard lock(stop_mutex);
        ++stopped;
        stop_cv.notify_all();
    };
    a->stop([&](tgcalls::FinalState) { on_stop(); });
    b->stop([&](tgcalls::FinalState) { on_stop(); });
    bool shutdown_ok;
    {
        std::unique_lock lock(stop_mutex);
        shutdown_ok = stop_cv.wait_for(lock, 8s, [&] { return stopped == 2; });
    }
    relay.reset();
    a.reset();
    b.reset();
    // ThreadLocalObject destruction is asynchronous. Drain each tgcalls thread
    // repeatedly so per-instance cleanup posted by the media thread can finish.
    auto threads = tgcalls::StaticThreads::getThreads();
    for (int pass = 0; pass < 4; ++pass) {
        threads->getMediaThread()->BlockingCall([] {});
        threads->getNetworkThread()->BlockingCall([] {});
        threads->getWorkerThread()->BlockingCall([] {});
    }
    if (!shutdown_ok) {
        std::fprintf(stderr, "loopback shutdown callbacks timed out: %d/2\n", stopped);
        return 2;
    }
    if (a_in < 5 || b_in < 5 || a_out < 5 || b_out < 5) {
        std::fprintf(stderr, "bidirectional non-silent media threshold was not reached\n");
        return 1;
    }
    return 0;
}
