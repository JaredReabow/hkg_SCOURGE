// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// TARGET: Gen5W_L 260128. Small vendor-side helper for the AirPlay receiver:
//   airplay-helper mdns <config>  register _airplay/_raop with the vendor mdnsd
//   airplay-helper fg <surface>   request the ivi foreground for a surface
//   airplay-helper home [APP_ID]  return foreground to AppHomeScreen
//
// Car observation (2026-12-16): the mfxsink surface 4020 is created by
// gst-launch in the gstreamer window pool, not on the display-plane list that
// iwm_request_fg(1, ...) searches. The vendor window manager treats display
// index -1 as "search all windows"; iwm_request_fg(-1, 4020) raises the video
// where display indexes 0..4 silently leave the window behind Home. The
// AppHomeScreen window's app_id string is "AppHomeScreen" (env APPID=11 is an
// ApplicationManager id, not a window app_id): iwm_request_fg_with_app_id(1,
// "AppHomeScreen") restores Home after surface 4020 is destroyed.
//
// It is deliberately dynamically linked against the vendor glibc, libdns_sd
// and libivi-window-manager-api: the static-musl Rust daemon cannot load those
// libraries. Nothing here is a vendor binary or contains vendor code.

#define _DEFAULT_SOURCE

#include <arpa/inet.h>
#include <errno.h>
#include <net/if.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>

/* Minimal dns_sd.h surface from the mDNSResponder client ABI. */
typedef struct _DNSServiceRef_t *DNSServiceRef;
typedef uint32_t DNSServiceFlags;
typedef int32_t DNSServiceErrorType;
typedef void (*DNSServiceRegisterReply)(DNSServiceRef, DNSServiceFlags,
                                        DNSServiceErrorType, const char *,
                                        const char *, const char *, const void *,
                                        uint16_t, void *);

extern DNSServiceErrorType DNSServiceRegister(
    DNSServiceRef *sdRef, DNSServiceFlags flags, uint32_t interfaceIndex,
    const char *name, const char *regtype, const char *domain,
    const char *host, uint16_t port, uint16_t txtLen, const void *txtRecord,
    DNSServiceRegisterReply callBack, void *context);
extern int DNSServiceRefSockFD(DNSServiceRef sdRef);
extern DNSServiceErrorType DNSServiceProcessResult(DNSServiceRef sdRef);
extern void DNSServiceRefDeallocate(DNSServiceRef sdRef);

enum {
    kDNSServiceErr_NoError = 0,
    /* The vendor libdns_sd rejects kDNSServiceFlagsNoAutoRename (0x8) with
     * a NULL host, returning kDNSServiceErr_BadParam (-65540). Register with
     * no flags and let the daemon disambiguate a duplicate name. */
    kDNSServiceFlagsNone = 0,
};

/* Vendor ivi window-manager client API. The signatures are the ones the
 * shipped library exports and the UI research documents; no vendor headers are
 * installed on the unit. */
extern int iwm_init(int unused);
extern int iwm_deinit(void);
extern int iwm_request_fg(int display, unsigned int surface_id);
extern int iwm_request_fg_with_app_id(int display, const char *app_id);

static volatile sig_atomic_t g_stop = 0;

static void on_signal(int signal_number) {
    (void)signal_number;
    g_stop = 1;
}

static void usage(const char *program) {
    fprintf(stderr,
            "usage: %s mdns CONFIG [READY]\n"
            "       %s fg SURFACE_ID\n"
            "       %s home [APP_ID]\n",
            program, program, program);
}

static char *trim(char *text) {
    while (*text == ' ' || *text == '\t') text++;
    char *end = text + strlen(text);
    while (end > text && (end[-1] == '\n' || end[-1] == '\r' ||
                          end[-1] == ' ' || end[-1] == '\t')) {
        *--end = '\0';
    }
    return text;
}

static int hex_value(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int hex_decode(const char *text, unsigned char **out, size_t *length) {
    size_t len = strlen(text);
    if (len % 2 != 0) return -1;
    unsigned char *bytes = malloc(len / 2 + 1);
    if (bytes == NULL) return -1;
    for (size_t i = 0; i < len; i += 2) {
        int high = hex_value(text[i]);
        int low = hex_value(text[i + 1]);
        if (high < 0 || low < 0) {
            free(bytes);
            return -1;
        }
        bytes[i / 2] = (unsigned char)((high << 4) | low);
    }
    *out = bytes;
    *length = len / 2;
    return 0;
}

struct mdns_config {
    char *interface_name;
    char *airplay_name;
    char *raop_name;
    uint16_t port;
    unsigned char *airplay_txt;
    size_t airplay_txt_len;
    unsigned char *raop_txt;
    size_t raop_txt_len;
};

static void free_config(struct mdns_config *config) {
    free(config->interface_name);
    free(config->airplay_name);
    free(config->raop_name);
    free(config->airplay_txt);
    free(config->raop_txt);
}

static int read_config(const char *path, struct mdns_config *config) {
    memset(config, 0, sizeof(*config));
    FILE *file = fopen(path, "r");
    if (file == NULL) {
        fprintf(stderr, "cannot open %s: %s\n", path, strerror(errno));
        return -1;
    }
    char line[4096];
    while (fgets(line, sizeof(line), file) != NULL) {
        char *text = trim(line);
        if (*text == '\0' || *text == '#') continue;
        char *equals = strchr(text, '=');
        if (equals == NULL) continue;
        *equals = '\0';
        char *key = trim(text);
        char *value = trim(equals + 1);
        if (strcmp(key, "interface") == 0) {
            free(config->interface_name);
            config->interface_name = strdup(value);
        } else if (strcmp(key, "airplay_name") == 0) {
            free(config->airplay_name);
            config->airplay_name = strdup(value);
        } else if (strcmp(key, "raop_name") == 0) {
            free(config->raop_name);
            config->raop_name = strdup(value);
        } else if (strcmp(key, "port") == 0) {
            long port = strtol(value, NULL, 10);
            if (port < 1 || port > 65535) {
                fprintf(stderr, "invalid port in %s\n", path);
                fclose(file);
                free_config(config);
                return -1;
            }
            config->port = (uint16_t)port;
        } else if (strcmp(key, "airplay_txt") == 0) {
            free(config->airplay_txt);
            if (hex_decode(value, &config->airplay_txt,
                           &config->airplay_txt_len) != 0) {
                fprintf(stderr, "invalid airplay_txt in %s\n", path);
                fclose(file);
                free_config(config);
                return -1;
            }
        } else if (strcmp(key, "raop_txt") == 0) {
            free(config->raop_txt);
            if (hex_decode(value, &config->raop_txt,
                           &config->raop_txt_len) != 0) {
                fprintf(stderr, "invalid raop_txt in %s\n", path);
                fclose(file);
                free_config(config);
                return -1;
            }
        }
    }
    fclose(file);
    if (config->airplay_name == NULL || config->raop_name == NULL ||
        config->airplay_txt == NULL || config->raop_txt == NULL ||
        config->port == 0) {
        fprintf(stderr, "incomplete mDNS config: %s\n", path);
        free_config(config);
        return -1;
    }
    return 0;
}

typedef struct {
    int airplay_ok;
    int raop_ok;
} RegistrationState;

static void register_reply(DNSServiceRef sd_ref, DNSServiceFlags flags,
                            DNSServiceErrorType error, const char *name,
                            const char *regtype, const char *domain,
                            const void *txt_record, uint16_t txt_len,
                            void *context) {
    (void)sd_ref;
    (void)flags;
    (void)name;
    (void)domain;
    (void)txt_record;
    (void)txt_len;
    RegistrationState *state = (RegistrationState *)context;
    if (error != kDNSServiceErr_NoError) {
        fprintf(stderr, "mDNS registration failed for %s: error %d\n",
                regtype != NULL ? regtype : "unknown", error);
        return;
    }
    if (regtype != NULL && strncmp(regtype, "_airplay._tcp", 13) == 0) {
        state->airplay_ok = 1;
    } else if (regtype != NULL && strncmp(regtype, "_raop._tcp", 10) == 0) {
        state->raop_ok = 1;
    }
}

static long elapsed_ms(const struct timespec *start) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (now.tv_sec - start->tv_sec) * 1000L +
           (now.tv_nsec - start->tv_nsec) / 1000000L;
}

static int run_mdns(const char *path, const char *ready_path) {
    struct mdns_config config;
    if (read_config(path, &config) != 0) return 1;

    uint32_t interface = 0;
    if (config.interface_name != NULL && config.interface_name[0] != '\0') {
        interface = if_nametoindex(config.interface_name);
        if (interface == 0) {
            fprintf(stderr, "unknown interface %s: %s\n",
                    config.interface_name, strerror(errno));
            free_config(&config);
            return 1;
        }
    }

    signal(SIGTERM, on_signal);
    signal(SIGINT, on_signal);

    DNSServiceRef airplay = NULL;
    DNSServiceRef raop = NULL;
    RegistrationState registration = {0, 0};
    DNSServiceErrorType error = DNSServiceRegister(
        &airplay, kDNSServiceFlagsNone, interface,
        config.airplay_name, "_airplay._tcp", NULL, NULL,
        htons(config.port), (uint16_t)config.airplay_txt_len,
        config.airplay_txt, register_reply, &registration);
    if (error != kDNSServiceErr_NoError) {
        fprintf(stderr, "cannot register _airplay._tcp: error %d\n", error);
        free_config(&config);
        return 1;
    }
    error = DNSServiceRegister(
        &raop, kDNSServiceFlagsNone, interface, config.raop_name,
        "_raop._tcp", NULL, NULL, htons(config.port),
        (uint16_t)config.raop_txt_len, config.raop_txt, register_reply, &registration);
    if (error != kDNSServiceErr_NoError) {
        fprintf(stderr, "cannot register _raop._tcp: error %d\n", error);
        DNSServiceRefDeallocate(airplay);
        free_config(&config);
        return 1;
    }
    int airplay_fd = DNSServiceRefSockFD(airplay);
    int raop_fd = DNSServiceRefSockFD(raop);
    if (airplay_fd < 0 || raop_fd < 0) {
        fprintf(stderr, "mDNS client socket is unavailable\n");
        DNSServiceRefDeallocate(airplay);
        DNSServiceRefDeallocate(raop);
        free_config(&config);
        return 1;
    }

    /* DNSServiceRegister queues the request; the daemon's answer arrives
     * through DNSServiceProcessResult on the client socket. Write the ready
     * marker only after both callbacks report success, otherwise the daemon
     * can advertise nothing while the receiver believes discovery is ready. */
    struct timespec registered_at;
    clock_gettime(CLOCK_MONOTONIC, &registered_at);
    while (!(registration.airplay_ok && registration.raop_ok) && !g_stop) {
        struct pollfd pending[2] = {
            {.fd = airplay_fd, .events = POLLIN},
            {.fd = raop_fd, .events = POLLIN},
        };
        int ready = poll(pending, 2, 100);
        if (ready < 0 && errno != EINTR) {
            fprintf(stderr, "mDNS registration poll failed: %s\n",
                    strerror(errno));
            break;
        }
        if (ready <= 0) {
            if (elapsed_ms(&registered_at) > 3000) break;
            continue;
        }
        if ((pending[0].revents & POLLIN) &&
            DNSServiceProcessResult(airplay) != kDNSServiceErr_NoError) {
            fprintf(stderr, "mDNS _airplay registration result failed\n");
            break;
        }
        if ((pending[1].revents & POLLIN) &&
            DNSServiceProcessResult(raop) != kDNSServiceErr_NoError) {
            fprintf(stderr, "mDNS _raop registration result failed\n");
            break;
        }
        if (elapsed_ms(&registered_at) > 3000) break;
    }
    if (!(registration.airplay_ok && registration.raop_ok)) {
        fprintf(stderr, "mDNS registration did not complete in time\n");
        DNSServiceRefDeallocate(airplay);
        DNSServiceRefDeallocate(raop);
        free_config(&config);
        return 1;
    }
    fprintf(stderr, "registered _airplay._tcp and _raop._tcp on %s port %u\n",
            config.interface_name != NULL ? config.interface_name : "all",
            config.port);
    if (ready_path != NULL && ready_path[0] != '\0') {
        FILE *ready = fopen(ready_path, "w");
        if (ready != NULL) {
            fprintf(ready, "ready\n");
            fclose(ready);
        } else {
            fprintf(stderr, "cannot write ready marker %s: %s\n", ready_path,
                    strerror(errno));
            DNSServiceRefDeallocate(airplay);
            DNSServiceRefDeallocate(raop);
            free_config(&config);
            return 1;
        }
    }
    free_config(&config);

    while (!g_stop) {
        struct pollfd fds[2] = {
            {.fd = airplay_fd, .events = POLLIN},
            {.fd = raop_fd, .events = POLLIN},
        };
        int ready = poll(fds, 2, 500);
        if (ready < 0 && errno != EINTR) {
            fprintf(stderr, "mDNS poll failed: %s\n", strerror(errno));
            break;
        }
        if (ready <= 0) continue;
        if (fds[0].revents & POLLIN) {
            if (DNSServiceProcessResult(airplay) != kDNSServiceErr_NoError) {
                fprintf(stderr, "mDNS _airplay result failed\n");
                break;
            }
        }
        if (fds[1].revents & POLLIN) {
            if (DNSServiceProcessResult(raop) != kDNSServiceErr_NoError) {
                fprintf(stderr, "mDNS _raop result failed\n");
                break;
            }
        }
    }
    DNSServiceRefDeallocate(airplay);
    DNSServiceRefDeallocate(raop);
    return 0;
}

/* The vendor library's convention, read from the shipped disassembly:
 * iwm_init() and iwm_request_fg*() return 1 when the request was queued and
 * 0 when the client is not initialized. They do not report "surface not
 * found", which the window manager decides asynchronously. */
static int run_fg(const char *surface_text) {
    char *end = NULL;
    long surface = strtol(surface_text, &end, 10);
    if (end == surface_text || *end != '\0' || surface <= 0 ||
        surface > 0x7fffffffL) {
        fprintf(stderr, "invalid surface id: %s\n", surface_text);
        return 2;
    }
    int init = iwm_init(0);
    if (init != 1) {
        fprintf(stderr, "iwm_init returned %d\n", init);
        return 1;
    }
    /* Display index -1 searches every window in the ivi window manager.
     * Display indexes 0..4 do not find the mfxsink surface created by
     * gst-launch in the gstreamer pool (car-observed 2026-12-16). */
    int result = iwm_request_fg(-1, (unsigned int)surface);
    iwm_deinit();
    if (result != 1) {
        fprintf(stderr, "iwm_request_fg(-1, %ld) returned %d\n", surface,
                result);
        return 1;
    }
    return 0;
}

static int run_home(const char *app_id) {
    if (app_id == NULL || app_id[0] == '\0') {
        app_id = "AppHomeScreen";
    }
    int init = iwm_init(0);
    if (init != 1) {
        fprintf(stderr, "iwm_init returned %d\n", init);
        return 1;
    }
    int result = iwm_request_fg_with_app_id(1, app_id);
    iwm_deinit();
    if (result != 1) {
        fprintf(stderr, "iwm_request_fg_with_app_id(%s) returned %d\n", app_id,
                result);
        return 1;
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        usage(argv[0]);
        return 2;
    }
    if (strcmp(argv[1], "mdns") == 0) {
        if (argc != 3 && argc != 4) {
            usage(argv[0]);
            return 2;
        }
        return run_mdns(argv[2], argc == 4 ? argv[3] : NULL);
    }
    if (strcmp(argv[1], "fg") == 0) {
        if (argc != 3) {
            usage(argv[0]);
            return 2;
        }
        return run_fg(argv[2]);
    }
    if (strcmp(argv[1], "home") == 0) {
        if (argc > 3) {
            usage(argv[0]);
            return 2;
        }
        return run_home(argc == 3 ? argv[2] : "AppHomeScreen");
    }
    usage(argv[0]);
    return 2;
}
