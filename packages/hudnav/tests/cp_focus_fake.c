/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Fake persistence client library for tests/test_cp_focus.sh: pclKeyReadData returns the text set by
 * fake_set(key, value) (as the real library does for AppProjection's QVariant-string keys), or -1 for an
 * unknown key. Counts writes so the test can prove the shim never writes.
 */
#include <string.h>

static char g_key[64], g_val[16];
static int g_writes;

void fake_set(const char *key, const char *val)
{
    strncpy(g_key, key, sizeof g_key - 1);
    strncpy(g_val, val, sizeof g_val - 1);
    g_key[sizeof g_key - 1] = g_val[sizeof g_val - 1] = '\0';
}

int fake_writes(void) { return g_writes; }

int pclKeyReadData(unsigned int ldbid, const char *resource_id, unsigned int user_no,
                   unsigned int seat_no, unsigned char *buffer, int buffer_size)
{
    (void)ldbid; (void)user_no; (void)seat_no;
    if (!resource_id || strcmp(resource_id, g_key) != 0) return -1;
    int n = (int)strlen(g_val);
    if (n > buffer_size) n = buffer_size;
    memcpy(buffer, g_val, (size_t)n);
    return n;
}

int pclKeyWriteData(unsigned int ldbid, const char *resource_id, unsigned int user_no,
                    unsigned int seat_no, unsigned char *buffer, int buffer_size)
{
    (void)ldbid; (void)resource_id; (void)user_no; (void)seat_no; (void)buffer;
    g_writes++;
    return buffer_size;
}
