#pragma once
#include <cstdlib>
#include <filesystem>
#include <string>

// Where one of Apple's files is, as in ../shell/src/assets.rs: the person's own, then what `liquidnix import` made for the whole computer.
inline std::string applePath(const std::string& name) {
    const char *only = getenv("LIQUIDNIX_APPLE"), *data = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    if (only && *only == '/')
        return std::string(only) + "/" + name;
    const auto      own = data && *data ? std::string(data) : std::string(home ? home : "") + "/.local/share";
    std::error_code none;
    for (const auto& place : {own + "/liquidnix/", own + "/macosui/" /* its first name */, std::string("/var/lib/liquidnix/apple/current/")})
        if (std::filesystem::exists(place + name, none))
            return place + name;
    return own + "/liquidnix/" + name;
}
