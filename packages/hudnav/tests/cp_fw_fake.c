/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Fake CarPlay app framework for tests/test_cp_focus.sh. Mirrors the two behaviours the shim relies on
 * (pinned on 260319 by tools/port_check.py): SetDelegate copies 0xa8 bytes of the delegate to priv+0x10,
 * and a started session calls the slot at delegate+0x20. RequestUI is recorded, not acted on.
 */
#include <string.h>

#define FAKE_DELEGATE_BASE 0x10
#define FAKE_DELEGATE_SIZE 0xa8
#define FAKE_STARTED_SLOT  0x20

static int g_requests;
static char g_last_url[64] = "(none)";

typedef long (*started_fn)(void *, void *);

int _Z30CarPlayAppFrameworkSetDelegateP26CarPlayAppFrameworkPrivatePK27CarPlayAppFrameworkDelegate(void *priv,
                                                                                               const void *delegate)
{
    if (!priv || !delegate) return -1;
    memcpy((char *)priv + FAKE_DELEGATE_BASE, delegate, FAKE_DELEGATE_SIZE);
    return 0;
}

int _Z28CarPlayAppFrameworkRequestUIP26CarPlayAppFrameworkPrivatePKc(void *priv, const char *url)
{
    (void)priv;
    g_requests++;
    strncpy(g_last_url, url ? url : "(null)", sizeof g_last_url - 1);
    return 0;
}

/* test hooks */
long fake_session_started(void *priv)
{
    started_fn fn;
    memcpy(&fn, (char *)priv + FAKE_DELEGATE_BASE + FAKE_STARTED_SLOT, sizeof fn);
    return fn ? fn((void *)0x1234, (void *)0x5678) : -1;
}

int fake_requests(void) { return g_requests; }
const char *fake_last_url(void) { return g_last_url; }
