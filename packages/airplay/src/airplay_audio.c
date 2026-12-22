// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// TARGET: Ioniq 5 Gen5W_L EU 260128.
//
// airplay-audio: feed raw AAC access units to the vendor GStreamer decoder.
//
// The vendor avdec_aac accepts ADTS/raw caps but not the LOAS/LATM output of
// its own aacparse; the AirPlay mirror sends raw AAC-ELD access units. This
// helper owns an appsrc with the explicit raw caps (and the AudioSpecificConfig
// in codec_data), reads one length-prefixed frame at a time from stdin, and
// lets avdec_aac/alsasink play it on the vendor media path.
//
// stdin protocol: u32 little-endian length, then that many coded bytes.
// A zero length is ignored; EOF ends the stream. The four-byte AAC-ELD
// no-data marker is dropped here as a second line of defence; the Rust
// receiver drops it before the pipe as well.

#define _DEFAULT_SOURCE

#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <gst/app/gstappsrc.h>
#include <gst/gst.h>

#define MAX_FRAME (1024U * 1024U)
#define MAX_QUEUED_BYTES (64U * 1024U)

static const unsigned char no_data_marker[4] = {0x00, 0x68, 0x34, 0x00};

static void usage(const char *program) {
    fprintf(stderr,
            "usage: %s [--rate N] [--channels N] [--spf N] [--asc HEX]\n"
            "          [--device NAME] [--volume F]\n"
            "          [--sink alsa|fakesink|pcm] [--pcm PATH] [--parse]\n",
            program);
}

static int parse_int(const char *text, int *out) {
    int value = 0;
    int digits = 0;
    for (const char *cursor = text; *cursor != '\0'; cursor++) {
        if (*cursor < '0' || *cursor > '9') return -1;
        if (value > 100000000) return -1;
        value = value * 10 + (*cursor - '0');
        digits++;
    }
    if (digits == 0) return -1;
    *out = value;
    return 0;
}

static int parse_double(const char *text, double *out) {
    int sign = 1;
    int digits = 0;
    double value = 0.0;
    if (*text == '-') {
        sign = -1;
        text++;
    } else if (*text == '+') {
        text++;
    }
    while (*text >= '0' && *text <= '9') {
        value = value * 10.0 + (*text - '0');
        text++;
        digits++;
    }
    if (*text == '.') {
        double scale = 0.1;
        text++;
        while (*text >= '0' && *text <= '9') {
            value += (*text - '0') * scale;
            scale *= 0.1;
            text++;
            digits++;
        }
    }
    if (digits == 0 || *text != '\0') return -1;
    *out = sign * value;
    return 0;
}

static int hex_value(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int decode_hex(const char *text, unsigned char *out, size_t capacity,
                      size_t *length) {
    size_t len = strlen(text);
    if (len % 2 != 0 || len / 2 > capacity || len == 0) return -1;
    for (size_t i = 0; i < len; i += 2) {
        int high = hex_value(text[i]);
        int low = hex_value(text[i + 1]);
        if (high < 0 || low < 0) return -1;
        out[i / 2] = (unsigned char)((high << 4) | low);
    }
    *length = len / 2;
    return 0;
}

static int read_full(int fd, void *buffer, size_t length) {
    unsigned char *cursor = buffer;
    size_t done = 0;
    while (done < length) {
        ssize_t got = read(fd, cursor + done, length - done);
        if (got == 0) return 0;
        if (got < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        done += (size_t)got;
    }
    return 1;
}

typedef struct {
    GstBus *bus;
    volatile gint eos;
} BusWatch;

/* A bus that is only read at end-of-stream has no opinion about a decoder
 * that failed while stdin was idle. This thread owns that opinion: it reports
 * the first asynchronous error and exits the helper, which closes the pipe
 * and lets the receiver restart a bounded number of times. */
static gpointer watch_bus(gpointer data) {
    BusWatch *watch = (BusWatch *)data;
    for (;;) {
        GstMessage *message = gst_bus_timed_pop_filtered(
            watch->bus, 200 * GST_MSECOND, GST_MESSAGE_ERROR | GST_MESSAGE_EOS);
        if (message == NULL) continue;
        if (GST_MESSAGE_TYPE(message) == GST_MESSAGE_ERROR) {
            GError *error = NULL;
            gchar *debug = NULL;
            gst_message_parse_error(message, &error, &debug);
            fprintf(stderr, "audio pipeline error: %s%s%s\n",
                    error != NULL ? error->message : "unknown",
                    debug != NULL ? " (" : "",
                    debug != NULL ? debug : "");
            fflush(stderr);
            if (error != NULL) g_error_free(error);
            g_free(debug);
            gst_message_unref(message);
            _exit(1);
        }
        g_atomic_int_set(&watch->eos, 1);
        gst_message_unref(message);
        return NULL;
    }
}

int main(int argc, char **argv) {
    int rate = 44100;
    int channels = 2;
    int samples_per_frame = 480;
    double volume = 0.5;
    const char *device = "media_mixer";
    const char *sink = "alsa";
    const char *pcm_path = NULL;
    int parse = 0;
    unsigned char asc[16];
    size_t asc_len = 4;
    asc[0] = 0xf8;
    asc[1] = 0xe8;
    asc[2] = 0x50;
    asc[3] = 0x00;

    for (int i = 1; i < argc; i++) {
        const char *arg = argv[i];
        const char *value = i + 1 < argc ? argv[i + 1] : NULL;
        if (strcmp(arg, "--help") == 0 || strcmp(arg, "-h") == 0) {
            usage(argv[0]);
            return 0;
        }
        if (strcmp(arg, "--parse") == 0) {
            parse = 1;
            continue;
        }
        if (strcmp(arg, "--rate") == 0) {
            if (value == NULL || parse_int(value, &rate) != 0) {
                fprintf(stderr, "--rate needs an integer\n");
                return 2;
            }
            i++;
        } else if (strcmp(arg, "--channels") == 0) {
            if (value == NULL || parse_int(value, &channels) != 0) {
                fprintf(stderr, "--channels needs an integer\n");
                return 2;
            }
            i++;
        } else if (strcmp(arg, "--spf") == 0) {
            if (value == NULL || parse_int(value, &samples_per_frame) != 0) {
                fprintf(stderr, "--spf needs an integer\n");
                return 2;
            }
            i++;
        } else if (strcmp(arg, "--asc") == 0) {
            if (value == NULL ||
                decode_hex(value, asc, sizeof(asc), &asc_len) != 0) {
                fprintf(stderr, "--asc needs an even-length hex value\n");
                return 2;
            }
            i++;
        } else if (strcmp(arg, "--device") == 0) {
            if (value == NULL) {
                fprintf(stderr, "--device needs a value\n");
                return 2;
            }
            device = value;
            i++;
        } else if (strcmp(arg, "--volume") == 0) {
            if (value == NULL || parse_double(value, &volume) != 0) {
                fprintf(stderr, "--volume needs a number\n");
                return 2;
            }
            i++;
        } else if (strcmp(arg, "--sink") == 0) {
            if (value == NULL) {
                fprintf(stderr, "--sink needs a value\n");
                return 2;
            }
            sink = value;
            i++;
        } else if (strcmp(arg, "--pcm") == 0) {
            if (value == NULL) {
                fprintf(stderr, "--pcm needs a path\n");
                return 2;
            }
            pcm_path = value;
            i++;
        } else {
            fprintf(stderr, "unknown argument: %s\n", arg);
            usage(argv[0]);
            return 2;
        }
    }
    if (rate <= 0 || channels <= 0 || samples_per_frame <= 0) {
        fprintf(stderr, "rate, channels and spf must be positive\n");
        return 2;
    }
    if (volume < 0.0) volume = 0.0;
    if (volume > 1.0) volume = 1.0;
    if (strcmp(sink, "pcm") == 0 && (pcm_path == NULL || pcm_path[0] == '\0')) {
        fprintf(stderr, "--sink pcm needs --pcm PATH\n");
        return 2;
    }

    gst_init(NULL, NULL);

    GString *description = g_string_new(
        "appsrc name=src is-live=true format=time max-bytes=65536 block=false ! "
        "queue ! ");
    if (parse) g_string_append(description, "aacparse ! ");
    g_string_append(description,
                    "avdec_aac ! audioconvert ! audioresample quality=10 ! ");
    if (strcmp(sink, "fakesink") == 0) {
        g_string_append(description, "fakesink sync=false");
    } else if (strcmp(sink, "alsa") == 0) {
        g_string_append_printf(description,
                               "volume name=vol volume=%.3f ! alsasink sync=false",
                               volume);
        if (device != NULL && device[0] != '\0') {
            g_string_append_printf(description, " device=%s", device);
        }
    } else if (strcmp(sink, "pcm") == 0) {
        g_string_append_printf(
            description,
            "audio/x-raw,format=S16LE,rate=48000,channels=2 ! "
            "filesink location=\"%s\" sync=false",
            pcm_path);
    } else {
        fprintf(stderr, "unknown --sink: %s\n", sink);
        g_string_free(description, TRUE);
        return 2;
    }

    GError *error = NULL;
    GstElement *pipeline = gst_parse_launch(description->str, &error);
    if (pipeline == NULL) {
        fprintf(stderr, "cannot build the audio pipeline: %s\n",
                error != NULL ? error->message : "unknown error");
        if (error != NULL) g_error_free(error);
        g_string_free(description, TRUE);
        return 1;
    }
    g_string_free(description, TRUE);

    GstElement *element = gst_bin_get_by_name(GST_BIN(pipeline), "src");
    if (element == NULL) {
        fprintf(stderr, "the audio pipeline has no appsrc\n");
        gst_object_unref(pipeline);
        return 1;
    }
    GstAppSrc *appsrc = GST_APP_SRC(element);

    GstCaps *caps = gst_caps_new_simple(
        "audio/mpeg", "mpegversion", G_TYPE_INT, 4, "stream-format",
        G_TYPE_STRING, "raw", "rate", G_TYPE_INT, rate, "channels",
        G_TYPE_INT, channels, NULL);
    GstBuffer *codec_data = gst_buffer_new_allocate(NULL, asc_len, NULL);
    if (codec_data == NULL) {
        fprintf(stderr, "cannot allocate codec_data\n");
        gst_caps_unref(caps);
        gst_object_unref(element);
        gst_object_unref(pipeline);
        return 1;
    }
    gst_buffer_fill(codec_data, 0, asc, asc_len);
    gst_caps_set_simple(caps, "codec_data", GST_TYPE_BUFFER, codec_data, NULL);
    gst_app_src_set_caps(appsrc, caps);
    g_object_set(appsrc, "block", FALSE, "max-bytes", (guint64)MAX_QUEUED_BYTES,
                 "is-live", TRUE, "format", GST_FORMAT_TIME, NULL);
    gst_caps_unref(caps);
    gst_buffer_unref(codec_data);
    gst_object_unref(element);

    GstBus *bus = gst_element_get_bus(pipeline);
    if (bus == NULL) {
        fprintf(stderr, "the audio pipeline has no bus\n");
        gst_object_unref(pipeline);
        return 1;
    }
    BusWatch watch = {bus, 0};
    g_thread_new("airplay-audio-bus", watch_bus, &watch);

    if (gst_element_set_state(pipeline, GST_STATE_PLAYING) ==
        GST_STATE_CHANGE_FAILURE) {
        fprintf(stderr, "the audio pipeline refused to start\n");
        gst_object_unref(bus);
        gst_object_unref(pipeline);
        return 1;
    }

    GstClockTime duration =
        gst_util_uint64_scale_int(GST_SECOND, samples_per_frame, rate);
    GstClockTime pts = 0;
    int result = 0;
    unsigned long dropped = 0;
    for (;;) {
        unsigned char header[4];
        int read_result = read_full(STDIN_FILENO, header, sizeof(header));
        if (read_result == 0) break;
        if (read_result < 0) {
            fprintf(stderr, "cannot read the frame header: %s\n",
                    strerror(errno));
            result = 1;
            break;
        }
        uint32_t length = (uint32_t)header[0] | ((uint32_t)header[1] << 8) |
                          ((uint32_t)header[2] << 16) |
                          ((uint32_t)header[3] << 24);
        if (length == 0) continue;
        if (length > MAX_FRAME) {
            fprintf(stderr, "frame length is implausible: %u\n", length);
            result = 1;
            break;
        }
        GstBuffer *buffer = gst_buffer_new_allocate(NULL, length, NULL);
        if (buffer == NULL) {
            fprintf(stderr, "cannot allocate a %u-byte frame\n", length);
            result = 1;
            break;
        }
        GstMapInfo map;
        if (!gst_buffer_map(buffer, &map, GST_MAP_WRITE)) {
            fprintf(stderr, "cannot map a %u-byte frame\n", length);
            gst_buffer_unref(buffer);
            result = 1;
            break;
        }
        int payload = read_full(STDIN_FILENO, map.data, length);
        int is_marker = length == sizeof(no_data_marker) &&
                        memcmp(map.data, no_data_marker,
                               sizeof(no_data_marker)) == 0;
        gst_buffer_unmap(buffer, &map);
        if (payload <= 0) {
            fprintf(stderr, "cannot read a %u-byte frame payload\n", length);
            gst_buffer_unref(buffer);
            result = 1;
            break;
        }
        if (is_marker) {
            /* The Rust receiver normally removes this before the pipe. Keep
             * the guard here too: a marker handed to avdec_aac is not audio. */
            gst_buffer_unref(buffer);
            continue;
        }
        if (gst_app_src_get_current_level_bytes(appsrc) > MAX_QUEUED_BYTES) {
            if (dropped++ == 0) {
                fprintf(stderr,
                        "audio queue is full; dropping coded frames until it drains\n");
            }
            gst_buffer_unref(buffer);
            continue;
        }
        GST_BUFFER_PTS(buffer) = pts;
        GST_BUFFER_DURATION(buffer) = duration;
        pts += duration;
        GstFlowReturn flow = gst_app_src_push_buffer(appsrc, buffer);
        if (flow != GST_FLOW_OK) {
            fprintf(stderr, "appsrc refused a frame: %s\n",
                    gst_flow_get_name(flow));
            result = 1;
            break;
        }
    }

    if (result == 0) {
        gst_app_src_end_of_stream(appsrc);
        for (int waited = 0; waited < 150; waited++) {
            if (g_atomic_int_get(&watch.eos)) break;
            g_usleep(100000);
        }
        if (!g_atomic_int_get(&watch.eos)) {
            fprintf(stderr, "the audio pipeline did not finish\n");
            result = 1;
        }
    }

    gst_element_set_state(pipeline, GST_STATE_NULL);
    gst_object_unref(bus);
    gst_object_unref(pipeline);
    return result;
}
