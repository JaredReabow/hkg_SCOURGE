/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Host probe for the aa_shim CarPlay-focus interposer (tests/test_cp_focus.sh), linked against
 * out/libpclfake.so (tests/cp_focus_fake.c). Usage: cp_focus_probe <key> <stored> <expected> [writes]
 * Reads <key> through pclKeyReadData (as AppProjection does, 256-byte zeroed buffer) and checks the
 * returned text equals <expected> ("ERR" = the call must fail) and that no write happened.
 */
#include <stdio.h>
#include <string.h>

extern void fake_set(const char *key, const char *val);
extern int fake_writes(void);
extern int pclKeyReadData(unsigned int, const char *, unsigned int, unsigned int, unsigned char *, int);

int main(int argc, char **argv)
{
    if (argc < 4) { fprintf(stderr, "usage: cp_focus_probe <key> <stored> <expected>\n"); return 2; }
    fake_set("APP_PROJECTION_CP_DISCONNECT_IN_FG", argv[2]);
    unsigned char buf[256];
    memset(buf, 0, sizeof buf);
    int r = pclKeyReadData(255, argv[1], 0, 0, buf, 256);
    const char *got = r < 0 ? "ERR" : (const char *)buf;
    if (strcmp(got, argv[3]) != 0) {
        fprintf(stderr, "FAIL key=%s stored=%s expected=%s got=%s (r=%d)\n", argv[1], argv[2], argv[3], got, r);
        return 1;
    }
    if (r >= 0 && r != (int)strlen(argv[2])) {
        fprintf(stderr, "FAIL length changed: %d\n", r);
        return 1;
    }
    if (fake_writes() != 0) { fprintf(stderr, "FAIL shim wrote to persistence\n"); return 1; }
    return 0;
}
