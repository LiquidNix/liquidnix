#include "menus.h"
#include "menus-server.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { WORDS = 5 };
struct Menu {
    struct wl_list     link;
    struct wl_resource *surface, *object;
    struct wl_listener surface_gone, object_gone;
    int                gtk;
    char*              words[WORDS]; // bus, then paths
};
struct App {
    struct wl_list link;
    pid_t          pid;
    char *         bus, *path;
};
static struct wl_list     g_menus = {&g_menus, &g_menus}, g_apps = {&g_apps, &g_apps}, g_shells = {&g_shells, &g_shells};
static struct wl_global * g_kde, *g_gtk;
static void (*g_changed)(void);
static char g_answer[4096];

static void changed(void) {
    if (g_changed)
        g_changed();
}
static void end(struct Menu* m) {
    wl_list_remove(&m->link);
    wl_list_remove(&m->object_gone.link);
    if (m->surface)
        wl_list_remove(&m->surface_gone.link);
    for (int i = 0; i < WORDS; i++)
        free(m->words[i]);
    free(m);
}
static void surface_gone(struct wl_listener* l, void* data) {
    struct Menu* m = wl_container_of(l, m, surface_gone);
    wl_list_remove(&m->surface_gone.link);
    m->surface = NULL;
}
static void object_gone(struct wl_listener* l, void* data) {
    struct Menu* m = wl_container_of(l, m, object_gone);
    const int    said = m->words[0] != NULL;
    end(m);
    if (said)
        changed();
}
static struct Menu* add(struct wl_resource* object, struct wl_resource* surface, int gtk) {
    struct Menu* m = calloc(1, sizeof *m);
    if (!m)
        return NULL;
    m->surface = surface, m->object = object, m->gtk = gtk;
    m->surface_gone.notify = surface_gone, m->object_gone.notify = object_gone;
    wl_resource_add_destroy_listener(surface, &m->surface_gone);
    wl_resource_add_destroy_listener(object, &m->object_gone);
    wl_list_insert(&g_menus, &m->link); // the newest first
    return m;
}
// Words are kept only if they can be written in a line with spaces between them, as names on the bus and paths can.
static void say(struct Menu* m, const char* const words[WORDS]) {
    for (int i = 0; i < WORDS; i++) {
        free(m->words[i]);
        m->words[i] = words[i] && *words[i] && strlen(words[i]) < 512 && !strpbrk(words[i], " \n\t") ? strdup(words[i]) : NULL;
    }
    changed();
}

// -- KDE's --

static void kde_address(struct wl_client* c, struct wl_resource* r, const char* service, const char* path) {
    struct Menu* m = wl_resource_get_user_data(r);
    if (m)
        say(m, (const char*[WORDS]){service, path});
}
static void release(struct wl_client* c, struct wl_resource* r) { wl_resource_destroy(r); }
static const struct org_kde_kwin_appmenu_interface KDE_MENU = {.set_address = kde_address, .release = release};
static void kde_create(struct wl_client* c, struct wl_resource* r, uint32_t id, struct wl_resource* surface) {
    struct wl_resource* o = wl_resource_create(c, &org_kde_kwin_appmenu_interface, wl_resource_get_version(r), id);
    if (!o)
        return wl_client_post_no_memory(c);
    wl_resource_set_implementation(o, &KDE_MENU, add(o, surface, 0), NULL);
}
static const struct org_kde_kwin_appmenu_manager_interface KDE = {.create = kde_create};
static void bind_kde(struct wl_client* c, void* data, uint32_t version, uint32_t id) {
    struct wl_resource* r = wl_resource_create(c, &org_kde_kwin_appmenu_manager_interface, version, id);
    if (!r)
        return wl_client_post_no_memory(c);
    wl_resource_set_implementation(r, &KDE, NULL, NULL);
}

// -- GTK's --

static void gtk_properties(struct wl_client* c, struct wl_resource* r, const char* id, const char* app_menu, const char* bar, const char* window, const char* application, const char* bus) {
    struct Menu* m = wl_resource_get_user_data(r);
    if (m)
        say(m, (const char*[WORDS]){bus, bar, app_menu, window, application});
}
static void nothing(struct wl_client* c, struct wl_resource* r) {}
static void present(struct wl_client* c, struct wl_resource* r, uint32_t time) {}
static const struct gtk_surface1_interface GTK_SURFACE = {.set_dbus_properties = gtk_properties, .set_modal = nothing, .unset_modal = nothing, .present = present};
static void gtk_surface(struct wl_client* c, struct wl_resource* r, uint32_t id, struct wl_resource* surface) {
    struct wl_resource* o = wl_resource_create(c, &gtk_surface1_interface, wl_resource_get_version(r), id);
    if (!o)
        return wl_client_post_no_memory(c);
    wl_resource_set_implementation(o, &GTK_SURFACE, add(o, surface, 1), NULL);
}
static void startup(struct wl_client* c, struct wl_resource* r, const char* id) {}
static void bell(struct wl_client* c, struct wl_resource* r, struct wl_resource* surface) {}
static const struct gtk_shell1_interface GTK = {.get_gtk_surface = gtk_surface, .set_startup_id = startup, .system_bell = bell};
static void shell_gone(struct wl_resource* r) { wl_list_remove(wl_resource_get_link(r)); }
static const uint32_t MENU_BAR = 2; // of gtk_shell1's capabilities: this desktop shows the menu bars
static void bind_gtk(struct wl_client* c, void* data, uint32_t version, uint32_t id) {
    struct wl_resource* r = wl_resource_create(c, &gtk_shell1_interface, version, id);
    if (!r)
        return wl_client_post_no_memory(c);
    wl_resource_set_implementation(r, &GTK, NULL, shell_gone);
    wl_list_insert(&g_shells, wl_resource_get_link(r));
    gtk_shell1_send_capabilities(r, g_gtk ? MENU_BAR : 0);
}

// -- For the plugin --

// An app may be about to bind a global that is just being taken away, so it is destroyed only after a while.
static int destroy_later(void* global) {
    wl_global_destroy(global);
    return 0;
}
static void withdraw(struct wl_display* display, struct wl_global** global) {
    if (!*global)
        return;
    wl_global_remove(*global);
    struct wl_event_source* timer = wl_event_loop_add_timer(wl_display_get_event_loop(display), destroy_later, *global);
    if (timer)
        wl_event_source_timer_update(timer, 5000);
    *global = NULL;
}
void liquidnix_menus_offer(struct wl_display* display, int on) {
    if (!!g_kde == !!on)
        return;
    if (on) {
        g_kde = wl_global_create(display, &org_kde_kwin_appmenu_manager_interface, 1, NULL, bind_kde);
        g_gtk = wl_global_create(display, &gtk_shell1_interface, 1, NULL, bind_gtk);
    } else {
        withdraw(display, &g_kde);
        withdraw(display, &g_gtk);
    }
    struct wl_resource* r;
    wl_resource_for_each(r, &g_shells) gtk_shell1_send_capabilities(r, on ? MENU_BAR : 0); // GTK apps show or hide their own bars
}
void liquidnix_menus_tell(void (*f)(void)) { g_changed = f; }

const char* liquidnix_menus_of(struct wl_resource* surface) {
    struct Menu* m;
    wl_list_for_each(m, &g_menus, link) {
        if (m->surface != surface || !m->words[0] || !m->words[1])
            continue;
        int n = snprintf(g_answer, sizeof g_answer, "%s", m->gtk ? "gtk" : "kde");
        for (int i = 0; i < (m->gtk ? WORDS : 2); i++)
            n += snprintf(g_answer + n, sizeof g_answer - n, " %s", m->words[i] ? m->words[i] : "-");
        return g_answer;
    }
    return NULL;
}
void liquidnix_menus_register(pid_t pid, const char* bus, const char* path) {
    struct App *a, *next;
    wl_list_for_each_safe(a, next, &g_apps, link) {
        if (pid && a->pid != pid)
            continue;
        wl_list_remove(&a->link);
        free(a->bus), free(a->path), free(a);
    }
    if (bus && path && (a = calloc(1, sizeof *a))) {
        a->pid = pid, a->bus = strdup(bus), a->path = strdup(path);
        wl_list_insert(&g_apps, &a->link);
    }
    changed();
}
const char* liquidnix_menus_registered(pid_t pid) {
    struct App* a;
    wl_list_for_each(a, &g_apps, link) if (a->pid == pid) {
        snprintf(g_answer, sizeof g_answer, "kde %s %s", a->bus, a->path);
        return g_answer;
    }
    return NULL;
}
