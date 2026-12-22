/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Host probe for the aa_shim CarPlay-focus session-start wrapper (tests/test_cp_focus.sh), linked against
 * out/libpclfake.so and out/libcpfwfake.so. Usage: cp_session_probe <agreed 0|1> <expected RequestUI count>
 * Registers a delegate whose session-started slot counts calls and returns 7, optionally "accepts the
 * disclaimer" (reads the DisconnectInFG key as AppProjection does), starts a session and waits.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

extern void fake_set(const char *key, const char *val);
extern int pclKeyReadData(unsigned int, const char *, unsigned int, unsigned int, unsigned char *, int);
extern int _Z30CarPlayAppFrameworkSetDelegateP26CarPlayAppFrameworkPrivatePK27CarPlayAppFrameworkDelegate(void *,
                                                                                                      const void *);
extern long fake_session_started(void *priv);
extern int fake_requests(void);
extern const char *fake_last_url(void);

static int g_started;
static void *g_args[2];

static long my_started(void *a, void *b)
{
    g_started++;
    g_args[0] = a; g_args[1] = b;
    return 7;
}

int main(int argc, char **argv)
{
    if (argc < 3) { fprintf(stderr, "usage: cp_session_probe <agreed> <expected>\n"); return 2; }
    int agreed = atoi(argv[1]), expected = atoi(argv[2]);
    static unsigned char priv[0x10 + 0xa8];
    void *delegate[0xa8 / sizeof(void *)];
    memset(delegate, 0, sizeof delegate);
    delegate[0x20 / sizeof(void *)] = (void *)my_started;
    if (_Z30CarPlayAppFrameworkSetDelegateP26CarPlayAppFrameworkPrivatePK27CarPlayAppFrameworkDelegate(priv, delegate))
        { fprintf(stderr, "FAIL SetDelegate\n"); return 1; }
    if (agreed) {
        unsigned char buf[256] = {0};
        fake_set("APP_PROJECTION_CP_DISCONNECT_IN_FG", "0");
        pclKeyReadData(255, "APP_PROJECTION_CP_DISCONNECT_IN_FG", 0, 0, buf, 256);
    }
    long r = fake_session_started(priv);
    struct timespec ts = { 0, 400 * 1000000L };
    nanosleep(&ts, NULL);
    int fails = 0;
    if (r != 7) { fprintf(stderr, "FAIL original return value lost (%ld)\n", r); fails++; }
    if (g_started != 1) { fprintf(stderr, "FAIL original called %d times\n", g_started); fails++; }
    if (g_args[0] != (void *)0x1234 || g_args[1] != (void *)0x5678) { fprintf(stderr, "FAIL args changed\n"); fails++; }
    if (fake_requests() != expected) {
        fprintf(stderr, "FAIL RequestUI count %d, expected %d\n", fake_requests(), expected); fails++;
    }
    if (expected && strcmp(fake_last_url(), "") != 0) {
        fprintf(stderr, "FAIL RequestUI url '%s'\n", fake_last_url()); fails++;
    }
    return fails ? 1 : 0;
}
