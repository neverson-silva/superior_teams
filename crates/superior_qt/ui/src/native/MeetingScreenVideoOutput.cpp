#include "MeetingScreenVideoOutput.hpp"

#include <QAbstractVideoBuffer>
#include <QMutexLocker>
#include <QMetaObject>
#include <QPointer>
#include <QVideoFrame>
#include <QVideoFrameFormat>
#include <QtQml/qqml.h>

#include <memory>

namespace {
ScreenVideoFrameDispatcher *frameDispatcher = nullptr;
constexpr qsizetype MaxFrameBytes = 64 * 1024 * 1024;

class OwnedI420VideoBuffer final : public QAbstractVideoBuffer
{
public:
    OwnedI420VideoBuffer(unsigned char *pixels, std::size_t length, int width, int height,
                         void (*release)(unsigned char *, std::size_t))
        : m_pixels(pixels), m_length(length), m_width(width), m_height(height), m_release(release)
    {
    }

    ~OwnedI420VideoBuffer() override
    {
        if (m_pixels && m_release)
            m_release(m_pixels, m_length);
    }

    MapData map(QVideoFrame::MapMode mode) override
    {
        if (mode == QVideoFrame::NotMapped || !m_pixels)
            return {};

        const int ySize = m_width * m_height;
        const int chromaWidth = m_width / 2;
        const int chromaHeight = m_height / 2;
        const int chromaSize = chromaWidth * chromaHeight;
        MapData data;
        data.planeCount = 3;
        data.bytesPerLine[0] = m_width;
        data.bytesPerLine[1] = chromaWidth;
        data.bytesPerLine[2] = chromaWidth;
        data.data[0] = m_pixels;
        data.data[1] = m_pixels + ySize;
        data.data[2] = m_pixels + ySize + chromaSize;
        data.dataSize[0] = ySize;
        data.dataSize[1] = chromaSize;
        data.dataSize[2] = chromaSize;
        return data;
    }

    QVideoFrameFormat format() const override
    {
        QVideoFrameFormat result(QSize(m_width, m_height), QVideoFrameFormat::Format_YUV420P);
        result.setColorRange(QVideoFrameFormat::ColorRange_Video);
        result.setColorSpace(QVideoFrameFormat::ColorSpace_BT709);
        return result;
    }

private:
    unsigned char *m_pixels = nullptr;
    std::size_t m_length = 0;
    int m_width = 0;
    int m_height = 0;
    void (*m_release)(unsigned char *, std::size_t) = nullptr;
};
}

MeetingScreenVideoOutput::MeetingScreenVideoOutput(QObject *parent)
    : QObject(parent)
{
}

void MeetingScreenVideoOutput::setTarget(QVideoSink *target)
{
    m_target = target;
    if (frameDispatcher)
        frameDispatcher->setTarget(target);
}

ScreenVideoFrameDispatcher::ScreenVideoFrameDispatcher(QObject *parent)
    : QObject(parent)
{
}

void ScreenVideoFrameDispatcher::setTarget(QVideoSink *target)
{
    m_target = target;
}

void ScreenVideoFrameDispatcher::enqueue(QVideoFrame frame)
{
    bool scheduleDelivery = false;
    {
        const QMutexLocker lock(&m_pendingMutex);
        m_pendingFrame = std::move(frame);
        m_hasPendingFrame = true;
        if (!m_deliveryQueued) {
            m_deliveryQueued = true;
            scheduleDelivery = true;
        }
    }
    if (scheduleDelivery) {
        QMetaObject::invokeMethod(this, [this]() { deliverPending(); }, Qt::QueuedConnection);
    }
}

void ScreenVideoFrameDispatcher::deliverPending()
{
    QVideoFrame frame;
    {
        const QMutexLocker lock(&m_pendingMutex);
        if (!m_hasPendingFrame) {
            m_deliveryQueued = false;
            return;
        }
        frame = std::move(m_pendingFrame);
        m_pendingFrame = QVideoFrame();
        m_hasPendingFrame = false;
        m_deliveryQueued = false;
    }
    if (m_target)
        m_target->setVideoFrame(frame);
}

extern "C" void register_meeting_screen_video_output()
{
    if (!frameDispatcher)
        // Keep the dispatcher alive until process exit. Decoder workers may
        // still be draining their bounded queues while Qt is shutting down;
        // QPointer clears the target on the GUI thread when its sink is gone.
        frameDispatcher = new ScreenVideoFrameDispatcher();
    qmlRegisterType<MeetingScreenVideoOutput>("SuperiorTeams.Native", 1, 0,
                                              "MeetingScreenVideoOutput");
}

extern "C" void superior_teams_submit_screen_i420(unsigned char *pixels,
                                                    std::size_t length,
                                                    int width,
                                                    int height,
                                                    void (*release)(unsigned char *, std::size_t))
{
    if (!pixels)
        return;
    auto buffer = std::make_unique<OwnedI420VideoBuffer>(pixels, length, width, height, release);
    if (width <= 0 || height <= 0 || width > 3840 || height > 2160 ||
        width % 2 != 0 || height % 2 != 0 || !release)
        return;
    const std::size_t expectedLength = static_cast<std::size_t>(width) * height * 3 / 2;
    if (expectedLength > MaxFrameBytes || length != expectedLength)
        return;

    auto *dispatcher = frameDispatcher;
    if (!dispatcher)
        return;

    QVideoFrame frame(std::move(buffer));
    dispatcher->enqueue(std::move(frame));
}
