/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Experimental AltUI host config writer (WIP).
 * Loopback-only HTTP service: POST /ui/altui validates the schema-1 layout
 * document and atomically writes <root>/ui/altui.json. The request cannot
 * choose a path; tests may override the base root on the command line only.
 */
#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

#define DEFAULT_ROOT "/rw_data/scourge"
#define DEFAULT_PORT 8105
#define MAX_HEADER 8192
#define MAX_BODY 16384
#define MAX_TOKEN 48
#define MAX_ENTRIES 64

struct json_parser {
    const char *s;
    size_t len;
    size_t pos;
    char error[128];
};

static void json_error(struct json_parser *p, const char *message) {
    if (p->error[0] == '\0')
        snprintf(p->error, sizeof(p->error), "%s at byte %zu", message, p->pos);
}

static void skip_ws(struct json_parser *p) {
    while (p->pos < p->len) {
        char c = p->s[p->pos];
        if (c == ' ' || c == '\t' || c == '\n' || c == '\r')
            p->pos++;
        else
            break;
    }
}

static int hex_value(char c) {
    if (c >= '0' && c <= '9')
        return c - '0';
    if (c >= 'a' && c <= 'f')
        return c - 'a' + 10;
    if (c >= 'A' && c <= 'F')
        return c - 'A' + 10;
    return -1;
}

/* Decode one \uXXXX escape (plus a surrogate pair when present) into UTF-8,
 * matching JSON.parse for well-formed input; unpaired surrogates are
 * rejected. Advances p->pos past the escape digits. */
static int parse_unicode_escape(struct json_parser *p, unsigned char *bytes,
                                size_t *nbytes) {
    if (p->pos + 4 > p->len) {
        json_error(p, "truncated unicode escape");
        return 0;
    }
    unsigned long code = 0;
    for (int i = 0; i < 4; i++) {
        int h = hex_value(p->s[p->pos + i]);
        if (h < 0) {
            json_error(p, "invalid unicode escape");
            return 0;
        }
        code = code * 16 + (unsigned long)h;
    }
    p->pos += 4;
    if (code >= 0xD800 && code <= 0xDBFF) {
        if (p->pos + 6 > p->len || p->s[p->pos] != '\\' || p->s[p->pos + 1] != 'u') {
            json_error(p, "unpaired surrogate escape");
            return 0;
        }
        unsigned long low = 0;
        for (int i = 0; i < 4; i++) {
            int h = hex_value(p->s[p->pos + 2 + i]);
            if (h < 0) {
                json_error(p, "invalid unicode escape");
                return 0;
            }
            low = low * 16 + (unsigned long)h;
        }
        if (low < 0xDC00 || low > 0xDFFF) {
            json_error(p, "unpaired surrogate escape");
            return 0;
        }
        p->pos += 6;
        code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
    } else if (code >= 0xDC00 && code <= 0xDFFF) {
        json_error(p, "unpaired surrogate escape");
        return 0;
    }
    if (code == 0) {
        json_error(p, "NUL escape not allowed");
        return 0;
    }
    if (code < 0x80) {
        bytes[0] = (unsigned char)code;
        *nbytes = 1;
    } else if (code < 0x800) {
        bytes[0] = (unsigned char)(0xC0 | (code >> 6));
        bytes[1] = (unsigned char)(0x80 | (code & 0x3F));
        *nbytes = 2;
    } else if (code < 0x10000) {
        bytes[0] = (unsigned char)(0xE0 | (code >> 12));
        bytes[1] = (unsigned char)(0x80 | ((code >> 6) & 0x3F));
        bytes[2] = (unsigned char)(0x80 | (code & 0x3F));
        *nbytes = 3;
    } else {
        bytes[0] = (unsigned char)(0xF0 | (code >> 18));
        bytes[1] = (unsigned char)(0x80 | ((code >> 12) & 0x3F));
        bytes[2] = (unsigned char)(0x80 | ((code >> 6) & 0x3F));
        bytes[3] = (unsigned char)(0x80 | (code & 0x3F));
        *nbytes = 4;
    }
    return 1;
}

static int parse_string(struct json_parser *p, char *out, size_t cap) {
    if (p->pos >= p->len || p->s[p->pos] != '"') {
        json_error(p, "expected string");
        return 0;
    }
    p->pos++;
    size_t n = 0;
    while (p->pos < p->len) {
        unsigned char c = (unsigned char)p->s[p->pos++];
        unsigned char bytes[4];
        size_t nbytes = 1;
        bytes[0] = c;
        if (c == '"') {
            if (out && cap > 0)
                out[n < cap ? n : cap - 1] = '\0';
            return 1;
        }
        if (c < 0x20) {
            json_error(p, "control character in string");
            return 0;
        }
        if (c == '\\') {
            if (p->pos >= p->len) {
                json_error(p, "truncated escape");
                return 0;
            }
            char e = p->s[p->pos++];
            if (e == '"' || e == '\\' || e == '/') {
                bytes[0] = (unsigned char)e;
            } else if (e == 'b') {
                bytes[0] = 0x08;
            } else if (e == 'f') {
                bytes[0] = 0x0C;
            } else if (e == 'n') {
                bytes[0] = 0x0A;
            } else if (e == 'r') {
                bytes[0] = 0x0D;
            } else if (e == 't') {
                bytes[0] = 0x09;
            } else if (e == 'u') {
                if (!parse_unicode_escape(p, bytes, &nbytes))
                    return 0;
            } else {
                json_error(p, "invalid escape");
                return 0;
            }
        }
        for (size_t i = 0; i < nbytes; i++) {
            if (out && cap > 0 && n + 1 < cap)
                out[n] = (char)bytes[i];
            n++;
        }
    }
    json_error(p, "unterminated string");
    return 0;
}

static int parse_number_raw(struct json_parser *p, long *whole_out) {
    size_t start = p->pos;
    if (p->pos < p->len && p->s[p->pos] == '-')
        p->pos++;
    if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) {
        json_error(p, "invalid number");
        return 0;
    }
    if (p->s[p->pos] == '0') {
        p->pos++;
        if (p->pos < p->len && isdigit((unsigned char)p->s[p->pos])) {
            json_error(p, "leading zero in number");
            return 0;
        }
    } else {
        while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos]))
            p->pos++;
    }
    int fractional = 0;
    if (p->pos < p->len && p->s[p->pos] == '.') {
        fractional = 1;
        p->pos++;
        if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) {
            json_error(p, "invalid fraction");
            return 0;
        }
        while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos]))
            p->pos++;
    }
    if (p->pos < p->len && (p->s[p->pos] == 'e' || p->s[p->pos] == 'E')) {
        fractional = 1;
        p->pos++;
        if (p->pos < p->len && (p->s[p->pos] == '+' || p->s[p->pos] == '-'))
            p->pos++;
        if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) {
            json_error(p, "invalid exponent");
            return 0;
        }
        while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos]))
            p->pos++;
    }
    if (whole_out) {
        if (fractional) {
            *whole_out = -1;
        } else {
            char tmp[32];
            size_t n = p->pos - start;
            if (n >= sizeof(tmp)) {
                json_error(p, "number too large");
                return 0;
            }
            memcpy(tmp, p->s + start, n);
            tmp[n] = '\0';
            char *end = NULL;
            errno = 0;
            long v = strtol(tmp, &end, 10);
            if (errno != 0 || !end || *end != '\0') {
                json_error(p, "number out of range");
                return 0;
            }
            *whole_out = v;
        }
    }
    return 1;
}

static int parse_literal(struct json_parser *p, const char *word) {
    size_t n = strlen(word);
    if (p->pos + n > p->len || memcmp(p->s + p->pos, word, n) != 0) {
        json_error(p, "invalid literal");
        return 0;
    }
    p->pos += n;
    return 1;
}

static int parse_value(struct json_parser *p, int depth);

static int parse_array(struct json_parser *p, int depth) {
    if (p->pos >= p->len || p->s[p->pos] != '[') {
        json_error(p, "expected array");
        return 0;
    }
    p->pos++;
    skip_ws(p);
    if (p->pos < p->len && p->s[p->pos] == ']') {
        p->pos++;
        return 1;
    }
    for (;;) {
        skip_ws(p);
        if (!parse_value(p, depth + 1))
            return 0;
        skip_ws(p);
        if (p->pos >= p->len) {
            json_error(p, "unterminated array");
            return 0;
        }
        if (p->s[p->pos] == ',') {
            p->pos++;
            continue;
        }
        if (p->s[p->pos] == ']') {
            p->pos++;
            return 1;
        }
        json_error(p, "expected ',' or ']'");
        return 0;
    }
}

static int parse_object(struct json_parser *p, int depth) {
    if (p->pos >= p->len || p->s[p->pos] != '{') {
        json_error(p, "expected object");
        return 0;
    }
    p->pos++;
    skip_ws(p);
    if (p->pos < p->len && p->s[p->pos] == '}') {
        p->pos++;
        return 1;
    }
    for (;;) {
        skip_ws(p);
        if (!parse_string(p, NULL, 0))
            return 0;
        skip_ws(p);
        if (p->pos >= p->len || p->s[p->pos] != ':') {
            json_error(p, "expected ':'");
            return 0;
        }
        p->pos++;
        skip_ws(p);
        if (!parse_value(p, depth + 1))
            return 0;
        skip_ws(p);
        if (p->pos >= p->len) {
            json_error(p, "unterminated object");
            return 0;
        }
        if (p->s[p->pos] == ',') {
            p->pos++;
            continue;
        }
        if (p->s[p->pos] == '}') {
            p->pos++;
            return 1;
        }
        json_error(p, "expected ',' or '}'");
        return 0;
    }
}

static int parse_value(struct json_parser *p, int depth) {
    if (depth > 8) {
        json_error(p, "nesting too deep");
        return 0;
    }
    skip_ws(p);
    if (p->pos >= p->len) {
        json_error(p, "unexpected end of JSON");
        return 0;
    }
    char c = p->s[p->pos];
    if (c == '"')
        return parse_string(p, NULL, 0);
    if (c == '{')
        return parse_object(p, depth);
    if (c == '[')
        return parse_array(p, depth);
    if (c == '-' || isdigit((unsigned char)c))
        return parse_number_raw(p, NULL);
    if (c == 't')
        return parse_literal(p, "true");
    if (c == 'f')
        return parse_literal(p, "false");
    if (c == 'n')
        return parse_literal(p, "null");
    json_error(p, "unexpected token");
    return 0;
}

static int valid_token(const char *token) {
    size_t n = strlen(token);
    if (n == 0 || n > MAX_TOKEN)
        return 0;
    if (strncmp(token, "id:", 3) == 0) {
        if (n < 4 || n > 8)
            return 0;
        for (size_t i = 3; i < n; i++) {
            if (!isdigit((unsigned char)token[i]))
                return 0;
        }
        return 1;
    }
    if (!isalnum((unsigned char)token[0]) || !islower((unsigned char)token[0]))
        return 0;
    for (size_t i = 0; i < n; i++) {
        char c = token[i];
        if (!(islower((unsigned char)c) || isdigit((unsigned char)c) || c == '-'))
            return 0;
    }
    return 1;
}

static int parse_token_array(struct json_parser *p) {
    if (p->pos >= p->len || p->s[p->pos] != '[') {
        json_error(p, "expected token array");
        return 0;
    }
    p->pos++;
    skip_ws(p);
    if (p->pos < p->len && p->s[p->pos] == ']') {
        p->pos++;
        return 1;
    }
    size_t count = 0;
    for (;;) {
        char token[MAX_TOKEN + 8];
        skip_ws(p);
        if (!parse_string(p, token, sizeof(token)))
            return 0;
        if (!valid_token(token)) {
            json_error(p, "invalid app token");
            return 0;
        }
        count++;
        if (count > MAX_ENTRIES) {
            json_error(p, "too many app tokens");
            return 0;
        }
        skip_ws(p);
        if (p->pos >= p->len) {
            json_error(p, "unterminated token array");
            return 0;
        }
        if (p->s[p->pos] == ',') {
            p->pos++;
            continue;
        }
        if (p->s[p->pos] == ']') {
            p->pos++;
            return 1;
        }
        json_error(p, "expected ',' or ']' in token array");
        return 0;
    }
}

/* Validate the schema-1 altui document: object with schema=1, optional
 * hidden [tokens], optional order [[tokens],[tokens]]; other fields are
 * ignored after syntax validation. */
static int validate_config(const char *body, size_t len, char *error, size_t error_cap) {
    struct json_parser p;
    memset(&p, 0, sizeof(p));
    p.s = body;
    p.len = len;
    skip_ws(&p);
    if (p.pos >= p.len || p.s[p.pos] != '{') {
        snprintf(error, error_cap, "body must be a JSON object");
        return 0;
    }
    p.pos++;
    skip_ws(&p);
    int seen_schema = 0;
    int schema_ok = 0;
    if (p.pos < p.len && p.s[p.pos] == '}') {
        snprintf(error, error_cap, "schema must be 1");
        return 0;
    }
    for (;;) {
        char key[32];
        skip_ws(&p);
        if (!parse_string(&p, key, sizeof(key))) {
            snprintf(error, error_cap, "%s", p.error);
            return 0;
        }
        skip_ws(&p);
        if (p.pos >= p.len || p.s[p.pos] != ':') {
            snprintf(error, error_cap, "expected ':' at byte %zu", p.pos);
            return 0;
        }
        p.pos++;
        skip_ws(&p);
        if (strcmp(key, "schema") == 0) {
            long v = -1;
            if (!parse_number_raw(&p, &v)) {
                snprintf(error, error_cap, "%s", p.error);
                return 0;
            }
            if (seen_schema) {
                snprintf(error, error_cap, "duplicate schema field");
                return 0;
            }
            seen_schema = 1;
            schema_ok = (v == 1);
            if (!schema_ok) {
                snprintf(error, error_cap, "schema must be 1");
                return 0;
            }
        } else if (strcmp(key, "hidden") == 0) {
            if (!parse_token_array(&p)) {
                snprintf(error, error_cap, "%s", p.error);
                return 0;
            }
        } else if (strcmp(key, "order") == 0) {
            if (p.pos >= p.len || p.s[p.pos] != '[') {
                snprintf(error, error_cap, "order must be an array of two page arrays");
                return 0;
            }
            p.pos++;
            skip_ws(&p);
            if (!parse_token_array(&p) || (skip_ws(&p), p.pos >= p.len || p.s[p.pos] != ',')) {
                snprintf(error, error_cap, "order must contain two page arrays");
                return 0;
            }
            p.pos++;
            skip_ws(&p);
            if (!parse_token_array(&p)) {
                snprintf(error, error_cap, "%s", p.error);
                return 0;
            }
            skip_ws(&p);
            if (p.pos >= p.len || p.s[p.pos] != ']') {
                snprintf(error, error_cap, "order must contain exactly two page arrays");
                return 0;
            }
            p.pos++;
        } else {
            if (!parse_value(&p, 1)) {
                snprintf(error, error_cap, "%s", p.error);
                return 0;
            }
        }
        skip_ws(&p);
        if (p.pos >= p.len) {
            snprintf(error, error_cap, "unterminated object");
            return 0;
        }
        if (p.s[p.pos] == ',') {
            p.pos++;
            continue;
        }
        if (p.s[p.pos] == '}') {
            p.pos++;
            break;
        }
        snprintf(error, error_cap, "expected ',' or '}' at byte %zu", p.pos);
        return 0;
    }
    skip_ws(&p);
    if (p.pos != p.len) {
        snprintf(error, error_cap, "trailing data after JSON object");
        return 0;
    }
    if (!seen_schema || !schema_ok) {
        snprintf(error, error_cap, "schema must be 1");
        return 0;
    }
    return 1;
}

static uint64_t fnv1a(const unsigned char *data, size_t len) {
    uint64_t h = 1469598103934665603ULL;
    for (size_t i = 0; i < len; i++) {
        h ^= data[i];
        h *= 1099511628211ULL;
    }
    return h;
}

static int write_all(int fd, const void *data, size_t len) {
    const char *p = data;
    while (len > 0) {
        ssize_t n = write(fd, p, len);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return -1;
        }
        p += n;
        len -= (size_t)n;
    }
    return 0;
}

static int atomic_write_file(const char *root, const char *body, size_t len,
                             char *error, size_t error_cap) {
    char dir[512];
    char path[600];
    char tmp[640];
    if (snprintf(dir, sizeof(dir), "%s/ui", root) >= (int)sizeof(dir)) {
        snprintf(error, error_cap, "config directory path too long");
        return 500;
    }
    if (snprintf(path, sizeof(path), "%s/altui.json", dir) >= (int)sizeof(path)) {
        snprintf(error, error_cap, "config path too long");
        return 500;
    }
    if (mkdir(root, 0755) != 0 && errno != EEXIST) {
        snprintf(error, error_cap, "cannot create config root: %s", strerror(errno));
        return 500;
    }
    if (mkdir(dir, 0755) != 0 && errno != EEXIST) {
        snprintf(error, error_cap, "cannot create ui directory: %s", strerror(errno));
        return 500;
    }
    if (snprintf(tmp, sizeof(tmp), "%s/.altui.json.tmp.%ld", dir, (long)getpid())
            >= (int)sizeof(tmp)) {
        snprintf(error, error_cap, "temporary path too long");
        return 500;
    }
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) {
        snprintf(error, error_cap, "cannot create temporary config: %s", strerror(errno));
        return 500;
    }
    if (fchmod(fd, 0644) != 0 || write_all(fd, body, len) != 0 || fsync(fd) != 0) {
        int saved = errno;
        close(fd);
        unlink(tmp);
        snprintf(error, error_cap, "cannot write temporary config: %s", strerror(saved));
        return 500;
    }
    if (close(fd) != 0) {
        int saved = errno;
        unlink(tmp);
        snprintf(error, error_cap, "cannot close temporary config: %s", strerror(saved));
        return 500;
    }
    if (rename(tmp, path) != 0) {
        int saved = errno;
        unlink(tmp);
        snprintf(error, error_cap, "cannot replace config: %s", strerror(saved));
        return 500;
    }
    int dfd = open(dir, O_RDONLY | O_DIRECTORY);
    if (dfd >= 0) {
        fsync(dfd);
        close(dfd);
    }
    return 0;
}

static void send_response(int fd, int status, const char *reason,
                          const char *body, size_t body_len) {
    char head[512];
    int n = snprintf(head, sizeof(head),
                     "HTTP/1.1 %d %s\r\n"
                     "Content-Type: application/json\r\n"
                     "Content-Length: %zu\r\n"
                     "Connection: close\r\n"
                     "Cache-Control: no-store\r\n"
                     "\r\n",
                     status, reason, body_len);
    if (n < 0)
        return;
    write_all(fd, head, (size_t)n);
    write_all(fd, body, body_len);
}

static void send_json_error(int fd, int status, const char *reason, const char *message) {
    char body[512];
    int n = snprintf(body, sizeof(body), "{\"ok\":false,\"error\":\"%s\"}", message);
    if (n < 0)
        return;
    send_response(fd, status, reason, body, (size_t)n);
}

static void handle_request(int fd, const char *root) {
    char buf[MAX_HEADER + MAX_BODY + 1];
    size_t used = 0;
    size_t header_end = 0;
    int has_header_end = 0;
    while (used < sizeof(buf) - 1) {
        ssize_t n = read(fd, buf + used, sizeof(buf) - 1 - used);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return;
        }
        if (n == 0)
            break;
        used += (size_t)n;
        buf[used] = '\0';
        const char *marker = strstr(buf, "\r\n\r\n");
        if (marker) {
            header_end = (size_t)(marker - buf) + 4;
            if (header_end > MAX_HEADER) {
                send_json_error(fd, 400, "Bad Request", "request headers too large");
                return;
            }
            has_header_end = 1;
            break;
        }
        if (used >= MAX_HEADER) {
            send_json_error(fd, 400, "Bad Request", "request headers too large");
            return;
        }
    }
    buf[used] = '\0';
    if (!has_header_end) {
        send_json_error(fd, 400, "Bad Request", "malformed HTTP request");
        return;
    }
    char line[512];
    size_t line_end = 0;
    while (line_end < header_end - 2 && buf[line_end] != '\r' && line_end < sizeof(line) - 1)
        line_end++;
    memcpy(line, buf, line_end);
    line[line_end] = '\0';
    char method[16];
    char target[256];
    if (sscanf(line, "%15s %255s", method, target) != 2) {
        send_json_error(fd, 400, "Bad Request", "malformed request line");
        return;
    }
    size_t content_length = 0;
    char host_header[128] = "";
    char content_type[64] = "";
    char origin_header[128] = "";
    const char *scan = buf + line_end;
    if (scan + 2 <= buf + header_end && scan[0] == '\r' && scan[1] == '\n')
        scan += 2;
    while (scan < buf + header_end - 2) {
        const char *next = strstr(scan, "\r\n");
        if (!next || next >= buf + header_end)
            break;
        if (next == scan)
            break;
        size_t line_len = (size_t)(next - scan);
        if (line_len >= 15 && strncasecmp(scan, "Content-Length:", 15) == 0) {
            char value[32];
            size_t vlen = line_len - 15;
            if (vlen >= sizeof(value)) {
                send_json_error(fd, 400, "Bad Request", "Content-Length too long");
                return;
            }
            memcpy(value, scan + 15, vlen);
            value[vlen] = '\0';
            char *end = NULL;
            errno = 0;
            unsigned long v = strtoul(value, &end, 10);
            while (end && *end == ' ')
                end++;
            if (errno != 0 || !end || end == value || *end != '\0') {
                send_json_error(fd, 400, "Bad Request", "invalid Content-Length");
                return;
            }
            content_length = (size_t)v;
        } else if (line_len >= 5 && strncasecmp(scan, "Host:", 5) == 0) {
            size_t start = 5;
            while (start < line_len && scan[start] == ' ')
                start++;
            size_t n = line_len - start;
            if (n >= sizeof(host_header)) n = sizeof(host_header) - 1;
            memcpy(host_header, scan + start, n);
            host_header[n] = '\0';
        } else if (line_len >= 13 && strncasecmp(scan, "Content-Type:", 13) == 0) {
            size_t start = 13;
            while (start < line_len && scan[start] == ' ')
                start++;
            size_t n = line_len - start;
            if (n >= sizeof(content_type)) n = sizeof(content_type) - 1;
            memcpy(content_type, scan + start, n);
            content_type[n] = '\0';
        } else if (line_len >= 7 && strncasecmp(scan, "Origin:", 7) == 0) {
            size_t start = 7;
            while (start < line_len && scan[start] == ' ')
                start++;
            size_t n = line_len - start;
            if (n >= sizeof(origin_header)) n = sizeof(origin_header) - 1;
            memcpy(origin_header, scan + start, n);
            origin_header[n] = '\0';
        }
        scan = next + 2;
    }
    size_t body_start = header_end;
    if (content_length > MAX_BODY) {
        // Drain a bounded amount of the oversized body so the client can
        // read the 413 response instead of seeing a connection reset.
        char sink[1024];
        size_t drained = used > body_start ? used - body_start : 0;
        while (drained < content_length && drained < 65536) {
            ssize_t n = read(fd, sink, sizeof(sink));
            if (n < 0) {
                if (errno == EINTR)
                    continue;
                break;
            }
            if (n == 0)
                break;
            drained += (size_t)n;
        }
        send_json_error(fd, 413, "Payload Too Large", "layout body too large");
        return;
    }
    while (used < body_start + content_length) {
        ssize_t n = read(fd, buf + used, sizeof(buf) - 1 - used);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return;
        }
        if (n == 0)
            break;
        used += (size_t)n;
    }
    if (used < body_start + content_length) {
        send_json_error(fd, 400, "Bad Request", "truncated request body");
        return;
    }
    const char *body = buf + body_start;
    size_t body_len = content_length;

    if (strcmp(method, "GET") == 0 && strcmp(target, "/health") == 0) {
        const char *ok = "{\"ok\":true}";
        send_response(fd, 200, "OK", ok, strlen(ok));
        return;
    }
    if (strcmp(target, "/ui/altui") != 0) {
        send_json_error(fd, 404, "Not Found", "unknown path");
        return;
    }
    if (strcmp(method, "POST") != 0) {
        send_json_error(fd, 405, "Method Not Allowed", "only POST is accepted");
        return;
    }
    if (host_header[0] != '\0') {
        int loopback = (strncmp(host_header, "127.0.0.1", 9) == 0
                        && (host_header[9] == '\0' || host_header[9] == ':'))
                       || (strncmp(host_header, "localhost", 9) == 0
                           && (host_header[9] == '\0' || host_header[9] == ':'));
        if (!loopback) {
            send_json_error(fd, 403, "Forbidden", "Host must be loopback");
            return;
        }
    }
    if (origin_header[0] != '\0') {
        /* Mirror the Host boundary check: the loopback host must end the
         * value or be followed by a port separator, so a prefix like
         * http://127.0.0.1.evil.example is refused. */
        int same_origin = (strncmp(origin_header, "http://127.0.0.1", 16) == 0
                           && (origin_header[16] == '\0' || origin_header[16] == ':'))
                          || (strncmp(origin_header, "http://localhost", 16) == 0
                              && (origin_header[16] == '\0' || origin_header[16] == ':'));
        if (!same_origin) {
            send_json_error(fd, 403, "Forbidden", "cross-origin requests are refused");
            return;
        }
    }
    if (strncasecmp(content_type, "application/json", 16) != 0) {
        send_json_error(fd, 415, "Unsupported Media Type",
                        "Content-Type must be application/json");
        return;
    }
    char error[160];
    error[0] = '\0';
    if (!validate_config(body, body_len, error, sizeof(error))) {
        char msg[256];
        snprintf(msg, sizeof(msg), "invalid layout: %s", error);
        send_json_error(fd, 400, "Bad Request", msg);
        return;
    }
    if (atomic_write_file(root, body, body_len, error, sizeof(error)) != 0) {
        send_json_error(fd, 500, "Internal Server Error", error);
        return;
    }
    char response[256];
    int n = snprintf(response, sizeof(response),
                     "{\"ok\":true,\"bytes\":%zu,\"fingerprint\":\"%016llx\"}",
                     body_len, (unsigned long long)fnv1a((const unsigned char *)body, body_len));
    send_response(fd, 200, "OK", response, n > 0 ? (size_t)n : 0);
}

static volatile sig_atomic_t stop_requested = 0;

static void on_signal(int signo) {
    (void)signo;
    stop_requested = 1;
}

static void usage(const char *prog) {
    fprintf(stderr, "usage: %s [--root DIR] [--port PORT]\n", prog);
}

int main(int argc, char **argv) {
    const char *root = DEFAULT_ROOT;
    int port = DEFAULT_PORT;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--root") == 0 && i + 1 < argc) {
            root = argv[++i];
        } else if (strcmp(argv[i], "--port") == 0 && i + 1 < argc) {
            char *end = NULL;
            long v = strtol(argv[++i], &end, 10);
            if (!end || *end != '\0' || v < 1 || v > 65535) {
                fprintf(stderr, "altui-configd: invalid port\n");
                return 2;
            }
            port = (int)v;
        } else {
            usage(argv[0]);
            return 2;
        }
    }
    signal(SIGPIPE, SIG_IGN);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = on_signal;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = 0;
    sigaction(SIGTERM, &sa, NULL);
    sigaction(SIGINT, &sa, NULL);
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    if (listener < 0) {
        perror("socket");
        return 1;
    }
    int one = 1;
    setsockopt(listener, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons((uint16_t)port);
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (bind(listener, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        perror("bind");
        close(listener);
        return 1;
    }
    if (listen(listener, 16) != 0) {
        perror("listen");
        close(listener);
        return 1;
    }
    fprintf(stderr, "altui-configd: listening on 127.0.0.1:%d root=%s\n", port, root);
    while (!stop_requested) {
        struct sockaddr_in peer;
        socklen_t peer_len = sizeof(peer);
        int cfd = accept(listener, (struct sockaddr *)&peer, &peer_len);
        if (cfd < 0) {
            if (errno == EINTR)
                continue;
            perror("accept");
            break;
        }
        struct timeval tv = { 5, 0 };
        setsockopt(cfd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
        setsockopt(cfd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
        handle_request(cfd, root);
        close(cfd);
    }
    close(listener);
    return 0;
}
