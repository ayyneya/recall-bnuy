/*
 * The byte kernels of Bunni's update patches (docs/bunni-delta-updates-spec.md, section 7.1). Built and run by
 * scripts/fork_delta.py only; system libraries only:
 *
 *   clang -O2 -o fork-delta-tool scripts/fork_delta.c -lz -lcompression      (macOS)
 *   cc -O2 -o fork-delta-tool scripts/fork_delta.c -lz -llzma                 (elsewhere, for the tests)
 *
 *   fork-delta-tool diff OLD OLDOFF OLDLEN NEW NEWOFF NEWLEN OUT
 *   fork-delta-tool gunzip IN OUT
 *   fork-delta-tool gzip IN OUT HEADERHEX TRAILERHEX LEVEL MEMLEVEL STRATEGY [LIMIT]
 *   fork-delta-tool xz IN OUT
 *   fork-delta-tool unxz IN OUT
 *
 * Exit status 0 on success, else 1 with one line on stderr.
 *
 * `diff` is the bsdiff 4.3 algorithm with 32-bit indices, ops instead of three streams, and an all-zero ADD written
 * as a COPY. qsufsort, split, matchlen and search are bsdiff 4.3's, unchanged apart from the integer type:
 *
 * Copyright 2003-2005 Colin Percival
 * All rights reserved
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted providing that the following conditions
 * are met:
 * 1. Redistributions of source code must retain the above copyright
 *    notice, this list of conditions and the following disclaimer.
 * 2. Redistributions in binary form must reproduce the above copyright
 *    notice, this list of conditions and the following disclaimer in the
 *    documentation and/or other materials provided with the distribution.
 *
 * THIS SOFTWARE IS PROVIDED BY THE AUTHOR ``AS IS'' AND ANY EXPRESS OR
 * IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
 * DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
 * OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
 * HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT,
 * STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING
 * IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <zlib.h>
#ifdef __APPLE__
#include <compression.h>
#else
#include <lzma.h>
#endif

#define MIN(x, y) (((x) < (y)) ? (x) : (y))
#define CHUNK (1 << 20)
#define MAX_DIFF_SIDE ((int64_t)0x7FFFFFF0)

static void die(const char *format, ...)
{
	va_list list;
	va_start(list, format);
	fputs("fork-delta-tool: ", stderr);
	vfprintf(stderr, format, list);
	fputc('\n', stderr);
	va_end(list);
	exit(1);
}

/* ---- files ---- */

typedef struct { const uint8_t *bytes; int64_t size; } mapped;

static mapped map_file(const char *path)
{
	mapped m = {NULL, 0};
	int fd = open(path, O_RDONLY);
	struct stat st;
	if (fd < 0 || fstat(fd, &st) != 0) die("cannot open %s: %s", path, strerror(errno));
	if (!S_ISREG(st.st_mode)) die("%s is not a regular file", path);
	m.size = (int64_t)st.st_size;
	if (m.size > 0) {
		void *p = mmap(NULL, (size_t)m.size, PROT_READ, MAP_PRIVATE, fd, 0);
		if (p == MAP_FAILED) die("cannot map %s: %s", path, strerror(errno));
		m.bytes = p;
	}
	close(fd);
	return m;
}

static FILE *create(const char *path)
{
	FILE *f = fopen(path, "wb");
	if (!f) die("cannot create %s: %s", path, strerror(errno));
	return f;
}

static void put(FILE *f, const void *p, size_t n)
{
	if (n && fwrite(p, 1, n, f) != n) die("write failed: %s", strerror(errno));
}

static void finish(FILE *f)
{
	if (fflush(f) != 0 || fsync(fileno(f)) != 0 || fclose(f) != 0) die("write failed: %s", strerror(errno));
}

static int64_t number(const char *text, int64_t low, int64_t high)
{
	char *end;
	errno = 0;
	long long v = strtoll(text, &end, 10);
	if (errno || end == text || *end || v < low || v > high) die("bad number: %s", text);
	return (int64_t)v;
}

/* ---- ops (section 4.4) ---- */

static void le64(uint8_t *p, uint64_t v)
{
	for (int i = 0; i < 8; i++) p[i] = (uint8_t)(v >> (8 * i));
}

static void emit_copy(FILE *out, int64_t base, int64_t length)
{
	uint8_t op[17];
	op[0] = 1;
	le64(op + 1, (uint64_t)base);
	le64(op + 9, (uint64_t)length);
	put(out, op, sizeof op);
}

static void emit_add(FILE *out, int64_t base, int64_t length, const uint8_t *o, const uint8_t *p)
{
	if (length <= 0) return;
	if (memcmp(o, p, (size_t)length) == 0) { emit_copy(out, base, length); return; }
	uint8_t op[17];
	op[0] = 2;
	le64(op + 1, (uint64_t)base);
	le64(op + 9, (uint64_t)length);
	put(out, op, sizeof op);
	uint8_t buffer[65536];
	for (int64_t done = 0; done < length;) {
		int64_t n = MIN(length - done, (int64_t)sizeof buffer);
		for (int64_t i = 0; i < n; i++) buffer[i] = (uint8_t)(p[done + i] - o[done + i]);
		put(out, buffer, (size_t)n);
		done += n;
	}
}

static void emit_insert(FILE *out, const uint8_t *p, int64_t length)
{
	if (length <= 0) return;
	uint8_t op[9];
	op[0] = 3;
	le64(op + 1, (uint64_t)length);
	put(out, op, sizeof op);
	put(out, p, (size_t)length);
}

/* ---- bsdiff 4.3 ---- */

static void split(int32_t *I, int32_t *V, int32_t start, int32_t len, int32_t h)
{
	int32_t i, j, k, x, tmp, jj, kk;

	if (len < 16) {
		for (k = start; k < start + len; k += j) {
			j = 1; x = V[I[k] + h];
			for (i = 1; k + i < start + len; i++) {
				if (V[I[k + i] + h] < x) {
					x = V[I[k + i] + h];
					j = 0;
				}
				if (V[I[k + i] + h] == x) {
					tmp = I[k + j]; I[k + j] = I[k + i]; I[k + i] = tmp;
					j++;
				}
			}
			for (i = 0; i < j; i++) V[I[k + i]] = k + j - 1;
			if (j == 1) I[k] = -1;
		}
		return;
	}

	x = V[I[start + len / 2] + h];
	jj = 0; kk = 0;
	for (i = start; i < start + len; i++) {
		if (V[I[i] + h] < x) jj++;
		if (V[I[i] + h] == x) kk++;
	}
	jj += start; kk += jj;

	i = start; j = 0; k = 0;
	while (i < jj) {
		if (V[I[i] + h] < x) {
			i++;
		} else if (V[I[i] + h] == x) {
			tmp = I[i]; I[i] = I[jj + j]; I[jj + j] = tmp;
			j++;
		} else {
			tmp = I[i]; I[i] = I[kk + k]; I[kk + k] = tmp;
			k++;
		}
	}

	while (jj + j < kk) {
		if (V[I[jj + j] + h] == x) {
			j++;
		} else {
			tmp = I[jj + j]; I[jj + j] = I[kk + k]; I[kk + k] = tmp;
			k++;
		}
	}

	if (jj > start) split(I, V, start, jj - start, h);

	for (i = 0; i < kk - jj; i++) V[I[jj + i]] = kk - 1;
	if (jj == kk - 1) I[jj] = -1;

	if (start + len > kk) split(I, V, kk, start + len - kk, h);
}

static void qsufsort(int32_t *I, int32_t *V, const uint8_t *old, int32_t oldsize)
{
	int32_t buckets[256];
	int32_t i, h, len;

	for (i = 0; i < 256; i++) buckets[i] = 0;
	for (i = 0; i < oldsize; i++) buckets[old[i]]++;
	for (i = 1; i < 256; i++) buckets[i] += buckets[i - 1];
	for (i = 255; i > 0; i--) buckets[i] = buckets[i - 1];
	buckets[0] = 0;

	for (i = 0; i < oldsize; i++) I[++buckets[old[i]]] = i;
	I[0] = oldsize;
	for (i = 0; i < oldsize; i++) V[i] = buckets[old[i]];
	V[oldsize] = 0;
	for (i = 1; i < 256; i++) if (buckets[i] == buckets[i - 1] + 1) I[buckets[i]] = -1;
	I[0] = -1;

	for (h = 1; I[0] != -(oldsize + 1); h += h) {
		len = 0;
		for (i = 0; i < oldsize + 1;) {
			if (I[i] < 0) {
				len -= I[i];
				i -= I[i];
			} else {
				if (len) I[i - len] = -len;
				len = V[I[i]] + 1 - i;
				split(I, V, i, len, h);
				i += len;
				len = 0;
			}
		}
		if (len) I[i - len] = -len;
	}

	for (i = 0; i < oldsize + 1; i++) I[V[i]] = i;
}

static int32_t matchlen(const uint8_t *old, int32_t oldsize, const uint8_t *new, int32_t newsize)
{
	int32_t i;
	for (i = 0; (i < oldsize) && (i < newsize); i++)
		if (old[i] != new[i]) break;
	return i;
}

static int32_t search(const int32_t *I, const uint8_t *old, int32_t oldsize,
		const uint8_t *new, int32_t newsize, int32_t st, int32_t en, int32_t *pos)
{
	int32_t x, y;

	while (en - st >= 2) {
		x = st + (en - st) / 2;
		if (memcmp(old + I[x], new, (size_t)MIN(oldsize - I[x], newsize)) < 0) st = x;
		else en = x;
	}
	x = matchlen(old + I[st], oldsize - I[st], new, newsize);
	y = matchlen(old + I[en], oldsize - I[en], new, newsize);
	if (x > y) { *pos = I[st]; return x; }
	*pos = I[en];
	return y;
}

static void diff(const uint8_t *old, int32_t oldsize, int64_t oldoff, const uint8_t *new, int32_t newsize, FILE *out)
{
	if (newsize == 0) return;
	if (oldsize == 0) { emit_insert(out, new, newsize); return; }

	int32_t *I = malloc(((size_t)oldsize + 1) * sizeof(int32_t));
	int32_t *V = malloc(((size_t)oldsize + 1) * sizeof(int32_t));
	if (!I || !V) die("out of memory");
	qsufsort(I, V, old, oldsize);
	free(V);

	int32_t scan = 0, len = 0, pos = 0, lastscan = 0, lastpos = 0, lastoffset = 0;
	int32_t oldscore, scsc, s, Sf, lenf, Sb, lenb, overlap, Ss, lens, i;
	while (scan < newsize) {
		oldscore = 0;
		for (scsc = scan += len; scan < newsize; scan++) {
			len = search(I, old, oldsize, new + scan, newsize - scan, 0, oldsize, &pos);
			for (; scsc < scan + len; scsc++)
				if (scsc + lastoffset >= 0 && scsc + lastoffset < oldsize && old[scsc + lastoffset] == new[scsc])
					oldscore++;
			if ((len == oldscore && len != 0) || len > oldscore + 8) break;
			if (scan + lastoffset >= 0 && scan + lastoffset < oldsize && old[scan + lastoffset] == new[scan])
				oldscore--;
		}
		if (len != oldscore || scan == newsize) {
			s = 0; Sf = 0; lenf = 0;
			for (i = 0; lastscan + i < scan && lastpos + i < oldsize;) {
				if (old[lastpos + i] == new[lastscan + i]) s++;
				i++;
				if (s * 2 - i > Sf * 2 - lenf) { Sf = s; lenf = i; }
			}
			lenb = 0;
			if (scan < newsize) {
				s = 0; Sb = 0;
				for (i = 1; scan >= lastscan + i && pos >= i; i++) {
					if (old[pos - i] == new[scan - i]) s++;
					if (s * 2 - i > Sb * 2 - lenb) { Sb = s; lenb = i; }
				}
			}
			if (lastscan + lenf > scan - lenb) {
				overlap = (lastscan + lenf) - (scan - lenb);
				s = 0; Ss = 0; lens = 0;
				for (i = 0; i < overlap; i++) {
					if (new[lastscan + lenf - overlap + i] == old[lastpos + lenf - overlap + i]) s++;
					if (new[scan - lenb + i] == old[pos - lenb + i]) s--;
					if (s > Ss) { Ss = s; lens = i + 1; }
				}
				lenf += lens - overlap;
				lenb -= lens;
			}
			emit_add(out, oldoff + lastpos, lenf, old + lastpos, new + lastscan);
			emit_insert(out, new + lastscan + lenf, (scan - lenb) - (lastscan + lenf));
			lastscan = scan - lenb; lastpos = pos - lenb; lastoffset = pos - scan;
		}
	}
	free(I);
}

static int command_diff(char **argv)
{
	mapped old = map_file(argv[0]), new = map_file(argv[3]);
	int64_t oldoff = number(argv[1], 0, INT64_MAX), oldlen = number(argv[2], 0, MAX_DIFF_SIDE);
	int64_t newoff = number(argv[4], 0, INT64_MAX), newlen = number(argv[5], 0, MAX_DIFF_SIDE);
	if (oldoff > old.size || oldlen > old.size - oldoff) die("OLD range outside the file");
	if (newoff > new.size || newlen > new.size - newoff) die("NEW range outside the file");
	FILE *out = create(argv[6]);
	diff(old.bytes ? old.bytes + oldoff : NULL, (int32_t)oldlen, oldoff,
	     new.bytes ? new.bytes + newoff : NULL, (int32_t)newlen, out);
	finish(out);
	return 0;
}

/* ---- gzip (RFC 1952), one member ---- */

static void hex(const uint8_t *p, size_t n)
{
	for (size_t i = 0; i < n; i++) printf("%02x", p[i]);
}

static size_t unhex(const char *text, uint8_t **out)
{
	size_t n = strlen(text);
	if (n % 2) die("odd hex");
	uint8_t *p = malloc(n / 2 + 1);
	if (!p) die("out of memory");
	for (size_t i = 0; i < n / 2; i++) {
		unsigned v;
		if (sscanf(text + 2 * i, "%2x", &v) != 1 || !strchr("0123456789abcdefABCDEF", text[2 * i]) ||
		    !strchr("0123456789abcdefABCDEF", text[2 * i + 1])) die("bad hex");
		p[i] = (uint8_t)v;
	}
	*out = p;
	return n / 2;
}

static int command_gunzip(char **argv)
{
	mapped in = map_file(argv[0]);
	const uint8_t *b = in.bytes;
	int64_t n = in.size, at = 10;
	if (n < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8) die("not a gzip file");
	uint8_t flags = b[3];
	if (flags & 0xe0) die("reserved gzip flags");
	if (flags & 4) {
		if (at + 2 > n) die("short gzip header");
		at += 2 + (b[at] | (b[at + 1] << 8));
	}
	for (int bit = 8; bit <= 16; bit <<= 1) {
		if (!(flags & bit)) continue;
		while (at < n && b[at]) at++;
		at++;
	}
	if (flags & 2) at += 2;
	if (at + 8 > n) die("short gzip header");

	z_stream z;
	memset(&z, 0, sizeof z);
	if (inflateInit2(&z, -15) != Z_OK) die("inflateInit2 failed");
	FILE *out = create(argv[1]);
	uint8_t *buffer = malloc(CHUNK);
	if (!buffer) die("out of memory");
	uLong crc = crc32(0L, Z_NULL, 0);
	uint64_t raw = 0;
	int64_t body = at, left = n - 8 - at;
	int status = Z_OK;
	while (status != Z_STREAM_END) {
		if (z.avail_in == 0 && left > 0) {
			uInt take = (uInt)MIN(left, (int64_t)CHUNK);
			z.next_in = (Bytef *)(b + body);
			z.avail_in = take;
			body += take; left -= take;
		}
		z.next_out = buffer;
		z.avail_out = CHUNK;
		status = inflate(&z, Z_NO_FLUSH);
		if (status != Z_OK && status != Z_STREAM_END) die("inflate failed (%d)", status);
		size_t got = CHUNK - z.avail_out;
		if (status == Z_OK && got == 0 && z.avail_in == 0 && left == 0) die("gzip body ends early");
		crc = crc32(crc, buffer, (uInt)got);
		raw += got;
		put(out, buffer, got);
	}
	if (z.avail_in != 0 || left != 0) die("bytes after the gzip body");
	inflateEnd(&z);
	finish(out);
	const uint8_t *t = b + n - 8;
	uint32_t want_crc = (uint32_t)t[0] | ((uint32_t)t[1] << 8) | ((uint32_t)t[2] << 16) | ((uint32_t)t[3] << 24);
	uint32_t want_len = (uint32_t)t[4] | ((uint32_t)t[5] << 8) | ((uint32_t)t[6] << 16) | ((uint32_t)t[7] << 24);
	if (want_crc != (uint32_t)crc || want_len != (uint32_t)raw) die("gzip trailer does not match its content");
	hex(b, (size_t)at);
	putchar(' ');
	hex(t, 8);
	printf(" %llu\n", (unsigned long long)raw);
	return 0;
}

static int command_gzip(int argc, char **argv)
{
	mapped in = map_file(argv[0]);
	uint8_t *header, *trailer;
	size_t header_size = unhex(argv[2], &header), trailer_size = unhex(argv[3], &trailer);
	int level = (int)number(argv[4], 1, 9), mem = (int)number(argv[5], 1, 9), strategy = (int)number(argv[6], 0, 4);
	int64_t limit = argc > 7 ? number(argv[7], 0, INT64_MAX) : -1;
	if (trailer_size != 8) die("the trailer is 8 bytes");
	int64_t feed = limit >= 0 ? MIN(limit, in.size) : in.size;

	z_stream z;
	memset(&z, 0, sizeof z);
	if (deflateInit2(&z, level, Z_DEFLATED, -15, mem, strategy) != Z_OK) die("deflateInit2 failed");
	FILE *out = create(argv[1]);
	put(out, header, header_size);
	uint8_t *buffer = malloc(CHUNK);
	if (!buffer) die("out of memory");
	int64_t at = 0;
	for (;;) {
		int last = at >= feed;
		if (last && limit >= 0) break;
		if (!last) {
			uInt take = (uInt)MIN(feed - at, (int64_t)CHUNK);
			z.next_in = (Bytef *)(in.bytes + at);
			z.avail_in = take;
			at += take;
		}
		int status;
		do {
			z.next_out = buffer;
			z.avail_out = CHUNK;
			status = deflate(&z, last ? Z_FINISH : Z_NO_FLUSH);
			if (status == Z_STREAM_ERROR) die("deflate failed");
			put(out, buffer, CHUNK - z.avail_out);
		} while (last ? status != Z_STREAM_END : (z.avail_in > 0 || z.avail_out == 0));
		if (last) break;
	}
	deflateEnd(&z);
	if (limit < 0) put(out, trailer, 8);
	finish(out);
	return 0;
}

/* ---- xz ---- */

static int command_xz(char **argv, int encode)
{
	mapped in = map_file(argv[0]);
	FILE *out = create(argv[1]);
	uint8_t *buffer = malloc(CHUNK);
	if (!buffer) die("out of memory");
	static const uint8_t nothing[1] = {0};
#ifdef __APPLE__
	compression_stream s;
	if (compression_stream_init(&s, encode ? COMPRESSION_STREAM_ENCODE : COMPRESSION_STREAM_DECODE, COMPRESSION_LZMA)
	    != COMPRESSION_STATUS_OK) die("compression_stream_init failed");
	s.src_ptr = in.bytes ? in.bytes : nothing;
	s.src_size = (size_t)in.size;
	for (;;) {
		s.dst_ptr = buffer;
		s.dst_size = CHUNK;
		size_t before = s.src_size;
		compression_status status = compression_stream_process(&s, COMPRESSION_STREAM_FINALIZE);
		if (status == COMPRESSION_STATUS_ERROR) die("lzma failed");
		size_t got = CHUNK - s.dst_size;
		put(out, buffer, got);
		if (status == COMPRESSION_STATUS_END) break;
		if (got == 0 && s.src_size == before) die("lzma stream ends early");
	}
	if (!encode && s.src_size != 0) die("bytes after the lzma stream");
	compression_stream_destroy(&s);
#else
	lzma_stream s = LZMA_STREAM_INIT;
	lzma_ret ret = encode ? lzma_easy_encoder(&s, 6, LZMA_CHECK_CRC64) : lzma_stream_decoder(&s, UINT64_MAX, 0);
	if (ret != LZMA_OK) die("lzma init failed");
	s.next_in = in.bytes ? in.bytes : nothing;
	s.avail_in = (size_t)in.size;
	for (;;) {
		s.next_out = buffer;
		s.avail_out = CHUNK;
		ret = lzma_code(&s, LZMA_FINISH);
		put(out, buffer, CHUNK - s.avail_out);
		if (ret == LZMA_STREAM_END) break;
		if (ret != LZMA_OK) die("lzma failed (%d)", (int)ret);
	}
	if (!encode && s.avail_in != 0) die("bytes after the lzma stream");
	lzma_end(&s);
#endif
	finish(out);
	return 0;
}

int main(int argc, char **argv)
{
	if (argc >= 2) {
		const char *c = argv[1];
		if (!strcmp(c, "diff") && argc == 9) return command_diff(argv + 2);
		if (!strcmp(c, "gunzip") && argc == 4) return command_gunzip(argv + 2);
		if (!strcmp(c, "gzip") && (argc == 9 || argc == 10)) return command_gzip(argc - 2, argv + 2);
		if (!strcmp(c, "xz") && argc == 4) return command_xz(argv + 2, 1);
		if (!strcmp(c, "unxz") && argc == 4) return command_xz(argv + 2, 0);
	}
	die("usage: diff OLD OLDOFF OLDLEN NEW NEWOFF NEWLEN OUT | gunzip IN OUT | "
	    "gzip IN OUT HEADERHEX TRAILERHEX LEVEL MEMLEVEL STRATEGY [LIMIT] | xz IN OUT | unxz IN OUT");
	return 1;
}
