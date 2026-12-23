/* liquidnix-hold: keeps the wallpaper on the screens while the login screen's compositor ends and the session's one starts.
   As root, started by its socket (liquidnix-hold.socket), which only greetd's user can open. What it is told:
       "HOLD", number of screens (u32), then for each: name (32 bytes, 0 at the end), width, height (u32), width * height * 4 bytes of B, G, R, x
   It answers "ready" once the pictures are on the graphics card. They belong to this program, so they stay when nobody controls the card. It takes
   control only when a screen would be empty otherwise, for the moment of showing its picture, and leaves as soon as the next compositor draws.
       liquidnix-hold --console     only gives the text console back, for when this was killed */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/kd.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
#include <xf86drm.h>
#include <xf86drmMode.h>

enum { SCREENS = 8, CARDS = 8, LARGEST = 8192 };

static struct screen {
    int card;
    uint32_t crtc, connector, picture;
    drmModeModeInfo mode;
} screens[SCREENS];
static int count, cards[CARDS], card_count;

/* The kernel's text console takes a screen that nobody controls. It is put aside meanwhile, and comes back whatever happens. */
static void console(char on) {
    for (int i = 0; i < 8; i++) {
        char path[64], name[96] = "";
        snprintf(path, sizeof path, "/sys/class/vtconsole/vtcon%d/name", i);
        FILE *f = fopen(path, "r");
        if (!f) continue;
        if (!fgets(name, sizeof name, f)) name[0] = 0;
        fclose(f);
        if (!strstr(name, "frame buffer")) continue;
        snprintf(path, sizeof path, "/sys/class/vtconsole/vtcon%d/bind", i);
        int d = open(path, O_WRONLY | O_CLOEXEC);
        if (d >= 0) {
            if (write(d, &on, 1) != 1) fprintf(stderr, "the text console does not answer: %s\n", strerror(errno));
            close(d);
        }
    }
}
static void leave(int signal) {
    (void)signal;
    console('1');
    _exit(1);
}
static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}
static int hear(int from, void *to, size_t size) {
    for (char *p = to; size;) {
        struct pollfd wait = {from, POLLIN, 0};
        if (poll(&wait, 1, 2000) <= 0) return 0;
        ssize_t n = read(from, p, size);
        if (n <= 0) return 0;
        p += n, size -= n;
    }
    return 1;
}

/* Finds the screen of that name that shows a picture of that size now, and puts the pixels on its card. 0: the connection is broken. */
static int take(int from, const char *name, uint32_t w, uint32_t h) {
    uint8_t *to = NULL;
    uint32_t pitch = w * 4;
    struct screen s = {.card = -1};
    for (int i = 0; i < card_count && s.card < 0; i++) {
        drmModeRes *all = drmModeGetResources(cards[i]);
        for (int k = 0; all && k < all->count_connectors && s.card < 0; k++) {
            drmModeConnector *c = drmModeGetConnectorCurrent(cards[i], all->connectors[k]);
            if (!c) continue;
            char is[32];
            const char *kind = drmModeGetConnectorTypeName(c->connector_type);
            snprintf(is, sizeof is, "%s-%u", kind ? kind : "Unknown", c->connector_type_id);
            drmModeEncoder *e = !strcmp(is, name) && c->encoder_id ? drmModeGetEncoder(cards[i], c->encoder_id) : NULL;
            drmModeCrtc *t = e && e->crtc_id ? drmModeGetCrtc(cards[i], e->crtc_id) : NULL;
            if (t && t->mode_valid && t->mode.hdisplay == w && t->mode.vdisplay == h) {
                struct drm_mode_create_dumb b = {.width = w, .height = h, .bpp = 32};
                struct drm_mode_map_dumb m = {0};
                if (!drmIoctl(cards[i], DRM_IOCTL_MODE_CREATE_DUMB, &b) && (m.handle = b.handle, !drmIoctl(cards[i], DRM_IOCTL_MODE_MAP_DUMB, &m))
                    && !drmModeAddFB(cards[i], w, h, 24, 32, b.pitch, b.handle, &s.picture)) {
                    to = mmap(NULL, b.size, PROT_READ | PROT_WRITE, MAP_SHARED, cards[i], m.offset);
                    if (to == MAP_FAILED) to = NULL;
                    else s.card = cards[i], s.crtc = t->crtc_id, s.connector = c->connector_id, s.mode = t->mode, pitch = b.pitch;
                }
            }
            drmModeFreeCrtc(t);
            drmModeFreeEncoder(e);
            drmModeFreeConnector(c);
        }
        drmModeFreeResources(all);
    }
    uint8_t *spare = to ? NULL : malloc(w * 4);
    for (uint32_t y = 0; y < h; y++)
        if ((!to && !spare) || !hear(from, to ? to + (size_t)y * pitch : spare, w * 4)) return 0;
    free(spare);
    if (to) screens[count++] = s;
    else fprintf(stderr, "%s with %u x %u is not there\n", name, w, h);
    return 1;
}

int main(int given, char **args) {
    if (given > 1 && !strcmp(args[1], "--console")) return console('1'), 0;
    if (!getenv("LISTEN_FDS")) return fprintf(stderr, "liquidnix-hold is started by its socket\n"), 2;
    int from = accept4(3, NULL, NULL, SOCK_CLOEXEC);
    if (from < 0) return perror("accept"), 1;
    for (int i = 0; i < 16 && card_count < CARDS; i++) {
        char path[32];
        snprintf(path, sizeof path, "/dev/dri/card%d", i);
        int d = open(path, O_RDWR | O_CLOEXEC);
        if (d < 0) continue;
        drmDropMaster(d); /* whoever opens a card that nobody controls gets it */
        cards[card_count++] = d;
    }
    char word[4];
    uint32_t n;
    if (!hear(from, word, 4) || memcmp(word, "HOLD", 4) || !hear(from, &n, 4) || n > SCREENS) return fprintf(stderr, "not understood\n"), 1;
    for (uint32_t i = 0; i < n; i++) {
        struct { char name[32]; uint32_t w, h; } about;
        if (!hear(from, &about, sizeof about) || about.name[31] || !about.w || !about.h || about.w > LARGEST || about.h > LARGEST || !take(from, about.name, about.w, about.h))
            return fprintf(stderr, "not understood\n"), 1;
    }
    if (!count) return fprintf(stderr, "no screen to hold\n"), 1;
    for (int s = 1; s < 16; s++) if (s == SIGTERM || s == SIGINT || s == SIGHUP || s == SIGSEGV) signal(s, leave);
    signal(SIGPIPE, SIG_IGN);
    console('0');
    if (write(from, "ready", 5) != 5) return console('1'), 1;
    close(from);

    /* The login screen has up to ten seconds to end and the session to begin. Looking needs no control over the card. */
    double began = now();
    int shown = 0, others = 0;
    while (now() - began < 10 && !others) {
        for (int i = 0; i < count; i++) {
            struct screen *s = &screens[i];
            drmModeCrtc *t = drmModeGetCrtc(s->card, s->crtc);
            int empty = !t || !t->mode_valid || !t->buffer_id, mine = t && t->buffer_id == s->picture;
            drmModeFreeCrtc(t);
            if (mine) continue;
            /* After our picture was there, another one can only be the next compositor's */
            if (!empty && shown >= count) { others = 1; break; }
            /* This fails as long as a compositor has the card */
            if (drmSetMaster(s->card)) continue;
            if (!drmModeSetCrtc(s->card, s->crtc, s->picture, 0, 0, &s->connector, 1, &s->mode)) shown++;
            drmDropMaster(s->card);
        }
        usleep(1000);
    }
    fprintf(stderr, "%.3f s, shown %d times on %d screens, %s\n", now() - began, shown, count, others ? "the next one draws" : "nobody came");
    console('1');
    return 0;
}
