#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct MeetingAudioBridge MeetingAudioBridge;

typedef struct MeetingAudioFormat {
    int32_t sample_rate;
    int32_t channels;
    int32_t sample_format; // Qt QAudioFormat::SampleFormat numeric value.
    int32_t bytes_per_frame;
} MeetingAudioFormat;

// Creates the bridge on the caller's Qt thread. Device ids may be null/empty
// to select the platform default. Queues are allocated before audio starts.
MeetingAudioBridge *meeting_audio_bridge_create(const char *input_device_id,
                                                const char *output_device_id);
void meeting_audio_bridge_destroy(MeetingAudioBridge *bridge);
int32_t meeting_audio_bridge_start(MeetingAudioBridge *bridge);
void meeting_audio_bridge_stop(MeetingAudioBridge *bridge);
MeetingAudioFormat meeting_audio_bridge_input_format(const MeetingAudioBridge *bridge);
MeetingAudioFormat meeting_audio_bridge_output_format(const MeetingAudioBridge *bridge);
// Nonblocking SPSC operations. Return the number of bytes copied.
size_t meeting_audio_bridge_read_capture(MeetingAudioBridge *bridge, uint8_t *dst,
                                         size_t capacity);
size_t meeting_audio_bridge_write_playback(MeetingAudioBridge *bridge,
                                           const uint8_t *src, size_t length);
// Copies a NUL-terminated diagnostic into dst and returns its full byte length.
size_t meeting_audio_bridge_error(const MeetingAudioBridge *bridge, char *dst,
                                  size_t capacity);

#ifdef __cplusplus
}
#endif
