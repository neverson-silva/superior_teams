#include "meeting_audio_bridge.h"

#include <QAudioDevice>
#include <QAudioFormat>
#include <QAudioSink>
#include <QAudioSource>
#include <QMediaDevices>
#include <QByteArray>
#include <QString>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <memory>
#include <vector>

namespace {
constexpr size_t kQueueBytes = 1024 * 1024;

// Single-producer/single-consumer byte ring. Monotonic counters distinguish
// full from empty; audio callbacks never lock, allocate, or wait.
class SpscRing {
public:
    SpscRing() : bytes_(kQueueBytes) {}

    size_t write(const uint8_t *src, size_t count) noexcept {
        const uint64_t w = write_.load(std::memory_order_relaxed);
        const uint64_t r = read_.load(std::memory_order_acquire);
        const size_t free = bytes_.size() - static_cast<size_t>(w - r);
        const size_t n = std::min(count, free);
        copy_in(w, src, n);
        write_.store(w + n, std::memory_order_release);
        return n;
    }

    size_t read(uint8_t *dst, size_t count) noexcept {
        const uint64_t r = read_.load(std::memory_order_relaxed);
        const uint64_t w = write_.load(std::memory_order_acquire);
        const size_t n = std::min(count, static_cast<size_t>(w - r));
        copy_out(r, dst, n);
        read_.store(r + n, std::memory_order_release);
        return n;
    }

private:
    void copy_in(uint64_t cursor, const uint8_t *src, size_t n) noexcept {
        const size_t at = static_cast<size_t>(cursor % bytes_.size());
        const size_t first = std::min(n, bytes_.size() - at);
        if (first) std::memcpy(bytes_.data() + at, src, first);
        if (n > first) std::memcpy(bytes_.data(), src + first, n - first);
    }
    void copy_out(uint64_t cursor, uint8_t *dst, size_t n) noexcept {
        const size_t at = static_cast<size_t>(cursor % bytes_.size());
        const size_t first = std::min(n, bytes_.size() - at);
        if (first) std::memcpy(dst, bytes_.data() + at, first);
        if (n > first) std::memcpy(dst + first, bytes_.data(), n - first);
    }

    std::vector<uint8_t> bytes_;
    alignas(64) std::atomic<uint64_t> read_{0};
    alignas(64) std::atomic<uint64_t> write_{0};
};

QAudioDevice select_device(const QList<QAudioDevice> &devices, const char *id) {
    if (id && *id) {
        const QByteArray wanted(id);
        for (const auto &device : devices)
            if (device.id() == wanted) return device;
    }
    return devices.isEmpty() ? QAudioDevice{} : devices.front();
}

MeetingAudioFormat describe(const QAudioFormat &format) {
    return {format.sampleRate(), format.channelCount(),
            static_cast<int32_t>(format.sampleFormat()), format.bytesPerFrame()};
}
} // namespace

struct MeetingAudioBridge {
    QAudioDevice input_device;
    QAudioDevice output_device;
    QAudioFormat input_format;
    QAudioFormat output_format;
    std::unique_ptr<QAudioSource> source;
    std::unique_ptr<QAudioSink> sink;
    SpscRing capture;
    SpscRing playback;
    QByteArray error;
};

extern "C" MeetingAudioBridge *meeting_audio_bridge_create(const char *input_id,
                                                            const char *output_id) {
    auto *bridge = new (std::nothrow) MeetingAudioBridge();
    if (!bridge) return nullptr;
    bridge->input_device = select_device(QMediaDevices::audioInputs(), input_id);
    bridge->output_device = select_device(QMediaDevices::audioOutputs(), output_id);
    if (bridge->input_device.isNull()) bridge->error = "No audio input device is available";
    else bridge->input_format = bridge->input_device.preferredFormat();
    if (bridge->output_device.isNull() && bridge->error.isEmpty())
        bridge->error = "No audio output device is available";
    else if (!bridge->output_device.isNull())
        bridge->output_format = bridge->output_device.preferredFormat();
    return bridge;
}

extern "C" void meeting_audio_bridge_destroy(MeetingAudioBridge *bridge) {
    if (!bridge) return;
    meeting_audio_bridge_stop(bridge);
    delete bridge;
}

extern "C" int32_t meeting_audio_bridge_start(MeetingAudioBridge *bridge) {
    if (!bridge) return -1;
    meeting_audio_bridge_stop(bridge);
    if (bridge->input_device.isNull() || bridge->output_device.isNull()) return -2;
    bridge->error.clear();
    bridge->source = std::make_unique<QAudioSource>(bridge->input_device,
                                                    bridge->input_format);
    bridge->sink = std::make_unique<QAudioSink>(bridge->output_device,
                                                bridge->output_format);
    bridge->source->start([bridge](char *data, qint64 length) -> qint64 {
        if (!data || length <= 0) return 0;
        const size_t copied = bridge->capture.write(
            reinterpret_cast<const uint8_t *>(data), static_cast<size_t>(length));
        // Drop newest samples on overflow instead of blocking the audio thread.
        return length;
    });
    bridge->sink->start([bridge](char *data, qint64 length) -> qint64 {
        if (!data || length <= 0) return 0;
        const size_t requested = static_cast<size_t>(length);
        const size_t copied = bridge->playback.read(
            reinterpret_cast<uint8_t *>(data), requested);
        if (copied < requested) std::memset(data + copied, 0, requested - copied);
        return length;
    });
    return 0;
}

extern "C" void meeting_audio_bridge_stop(MeetingAudioBridge *bridge) {
    if (!bridge) return;
    if (bridge->source) { bridge->source->stop(); bridge->source.reset(); }
    if (bridge->sink) { bridge->sink->stop(); bridge->sink.reset(); }
}

extern "C" MeetingAudioFormat meeting_audio_bridge_input_format(
    const MeetingAudioBridge *bridge) {
    return bridge ? describe(bridge->input_format) : MeetingAudioFormat{};
}

extern "C" MeetingAudioFormat meeting_audio_bridge_output_format(
    const MeetingAudioBridge *bridge) {
    return bridge ? describe(bridge->output_format) : MeetingAudioFormat{};
}

extern "C" size_t meeting_audio_bridge_read_capture(MeetingAudioBridge *bridge,
                                                     uint8_t *dst, size_t capacity) {
    if (!bridge || !dst || !capacity) return 0;
    return bridge->capture.read(dst, capacity);
}

extern "C" size_t meeting_audio_bridge_write_playback(MeetingAudioBridge *bridge,
                                                      const uint8_t *src,
                                                      size_t length) {
    if (!bridge || !src || !length) return 0;
    return bridge->playback.write(src, length);
}

extern "C" size_t meeting_audio_bridge_error(const MeetingAudioBridge *bridge,
                                             char *dst, size_t capacity) {
    if (!bridge) return 0;
    const size_t length = static_cast<size_t>(bridge->error.size());
    if (dst && capacity) {
        const size_t copy = std::min(length, capacity - 1);
        std::memcpy(dst, bridge->error.constData(), copy);
        dst[copy] = '\0';
    }
    return length;
}
