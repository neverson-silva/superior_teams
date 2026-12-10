#pragma once

#include <QObject>
#include <QMutex>
#include <QPointer>
#include <QVideoFrame>
#include <QVideoSink>

#include <cstddef>

class ScreenVideoFrameDispatcher;

class MeetingScreenVideoOutput : public QObject
{
    Q_OBJECT
    Q_PROPERTY(QVideoSink *target READ target WRITE setTarget)

public:
    explicit MeetingScreenVideoOutput(QObject *parent = nullptr);
    QVideoSink *target() const { return m_target; }
    void setTarget(QVideoSink *target);

private:
    QPointer<QVideoSink> m_target;
};

class ScreenVideoFrameDispatcher : public QObject
{
    Q_OBJECT
public:
    explicit ScreenVideoFrameDispatcher(QObject *parent = nullptr);
    void setTarget(QVideoSink *target);
    void enqueue(QVideoFrame frame);

private:
    void deliverPending();

    QPointer<QVideoSink> m_target;
    QMutex m_pendingMutex;
    QVideoFrame m_pendingFrame;
    bool m_deliveryQueued = false;
    bool m_hasPendingFrame = false;
};

extern "C" void register_meeting_screen_video_output();
extern "C" void superior_teams_submit_screen_i420(unsigned char *pixels,
                                                    std::size_t length,
                                                    int width,
                                                    int height,
                                                    void (*release)(unsigned char *, std::size_t));
