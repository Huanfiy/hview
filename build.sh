#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
# gtk-rs contains the bindings. Ubuntu 24.04 can also link against just
# the three runtime SONAMEs missing pkg-config files on a GNOME desktop.
if ! pkg-config --exists 'gtk4 >= 4.14'; then
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    runtime() {
        local pc=$1 pkg=$2 lib=$3 version so
        version=$(dpkg-query -W -f='${Version}' "$pkg")
        so=$(dpkg-query -L "$pkg" | grep -F "/lib$lib.so." | grep -E '\.so\.[0-9]+$')
        test -f "$so"
        ln -s "$so" "$tmp/lib$lib.so"
        printf 'Name: %s\nDescription: %s\nVersion: %s\nLibs: -L%s -l%s\n' \
            "$pc" "$pkg" "${version%%[-+]*}" "$tmp" "$lib" >"$tmp/$pc.pc"
    }
    runtime gtk4 libgtk-4-1 gtk-4
    runtime graphene-gobject-1.0 libgraphene-1.0-0 graphene-1.0
    runtime gdk-pixbuf-2.0 libgdk-pixbuf-2.0-0 gdk_pixbuf-2.0
    export PKG_CONFIG_PATH="$tmp${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
fi
if (($# == 0)); then set -- build; fi
cargo "$@" --release --locked
