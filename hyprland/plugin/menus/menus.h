// Where apps have their menus: KDE's and GTK's protocols for a menu bar outside of the window, and the list of those that register over D-Bus.
//
// This is a library of its own that stays in memory for good. An app keeps its objects of these protocols for as long as it runs, and each points to
// functions here. If they went away with the plugin, the app's next request would end Hyprland; destroying the objects would end the app. It also keeps what the
// apps have said, which they say only once.
#pragma once
#include <sys/types.h>
struct wl_display;
struct wl_resource;

// Offers the protocols to apps that start from now on, or no longer.
void liquidnix_menus_offer(struct wl_display* display, int on);
// Called when an app says something new. May be NULL.
void liquidnix_menus_tell(void (*changed)(void));
// "kde BUS PATH" or "gtk BUS MENUBAR APP_MENU WINDOW APPLICATION", with - for what is missing; NULL: nothing. Stays valid until the next call.
const char* liquidnix_menus_of(struct wl_resource* surface);
// An app with this process id has registered, or with a bus of NULL, all with this one have gone (pid 0) or this one has.
void        liquidnix_menus_register(pid_t pid, const char* bus, const char* path);
const char* liquidnix_menus_registered(pid_t pid);
