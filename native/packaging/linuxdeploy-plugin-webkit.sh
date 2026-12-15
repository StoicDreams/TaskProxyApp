#!/usr/bin/env bash
# A linuxdeploy input plugin that makes the AppImage's isolated web view work on every distribution.
#
# The WebKitGTK library bundled in the AppImage starts its helper programs (WebKitNetworkProcess, WebKitWebProcess)
# from the folder it was built for, written into it as an absolute path, such as Ubuntu's
# /usr/lib/x86_64-linux-gnu/webkit2gtk-4.1. On a distribution that keeps them elsewhere (Arch's /usr/lib/webkit2gtk-4.1)
# that folder doesn't exist, and WebKit aborts the whole app the first time a web view is made (a website in a page,
# an HTML preview, or a video played in the web view).
#
# This copies the helpers (and the injected bundle) from that folder on the computer making the AppImage into the
# AppDir at the same path under usr/, and makes the library's path relative, as Tauri's AppImages do: "/usr" becomes
# "././", the same length, so the library reads ././/lib/x86_64-linux-gnu/webkit2gtk-4.1, which AppRun (it starts the
# app in $APPDIR/usr) finds inside the AppImage. Only WebKit's own folder is changed, never other /usr paths the
# library reads. (The helpers need only libraries the app's WebKit already brought in; AppRun puts them on
# LD_LIBRARY_PATH. Copied by name with cargo-packager's `libs`, other WebKit versions' helpers came too, with all of
# GTK 4.)
#
# GLib does TLS in a module it loads by itself (glib-networking's libgiognutls.so), which no library names, so
# linuxdeploy never sees it. The GLib bundled looks for it in the folder it was built for too, so without it here every
# https site showed only "TLS support is not available" (2026-12-15). It's copied into usr/lib/gio/modules, with the
# libraries it needs that GLib itself doesn't; the app points GLib there as it starts (`webkit_check::tls_modules`).
#
# deploy.yml copies this file into cargo-packager's tools folder before packaging, as linuxdeploy-plugin-webkit.sh.
set -euo pipefail

case "${1:-}" in
    --plugin-api-version) echo "0"; exit 0 ;;
    --plugin-type) echo "input"; exit 0 ;;
esac

appdir=""
while [ $# -gt 0 ]; do
    case "$1" in
        --appdir) appdir="$2"; shift 2 ;;
        --appdir=*) appdir="${1#--appdir=}"; shift ;;
        *) shift ;;
    esac
done
if [ -z "$appdir" ]; then
    echo "linuxdeploy-plugin-webkit: --appdir is needed" >&2
    exit 1
fi

shopt -s nullglob
libraries=("$appdir"/usr/lib/libwebkit2gtk-4.1.so*)
if [ ${#libraries[@]} -eq 0 ]; then
    echo "linuxdeploy-plugin-webkit: no WebKitGTK library in $appdir/usr/lib" >&2
    exit 1
fi

for library in "${libraries[@]}"; do
    [ -L "$library" ] && continue
    # The helpers' folder written into the library (also the start of its injected bundle's folder)
    folder=$(grep -a -o -m 1 -E '/usr/lib[A-Za-z0-9_./-]*/webkit2gtk-4\.1' "$library" | head -n 1 || true)
    if [ -z "$folder" ]; then
        if grep -a -q -E '\./\./[A-Za-z0-9_./-]*/webkit2gtk-4\.1' "$library"; then
            echo "linuxdeploy-plugin-webkit: $library already looks for its helpers in the AppImage"
            continue
        fi
        echo "linuxdeploy-plugin-webkit: no helper folder found in $library" >&2
        exit 1
    fi
    inside="$appdir/usr/${folder#/usr/}"
    mkdir -p "$inside"
    for helper in WebKitNetworkProcess WebKitWebProcess WebKitGPUProcess; do
        if [ -x "$folder/$helper" ]; then
            install -m 755 "$folder/$helper" "$inside/$helper"
        fi
    done
    if [ -d "$folder/injected-bundle" ]; then
        cp -r "$folder/injected-bundle" "$inside/"
    fi
    for helper in WebKitNetworkProcess WebKitWebProcess; do
        if [ ! -x "$inside/$helper" ]; then
            echo "linuxdeploy-plugin-webkit: $folder/$helper isn't on this computer to copy (is libwebkit2gtk-4.1 installed whole?)" >&2
            exit 1
        fi
    done
    relative="././${folder#/usr}"
    escaped=$(printf '%s' "$folder" | sed -e 's/[.[\*^$/]/\\&/g')
    sed -i -e "s/${escaped}/$(printf '%s' "$relative" | sed -e 's/[\/&]/\\&/g')/g" "$library"
    echo "linuxdeploy-plugin-webkit: $library now starts its helpers from $relative (in \$APPDIR/usr)"
done

# GLib's TLS module, and its libraries
modules=$(pkg-config --variable=giomoduledir gio-2.0 || true)
module="$modules/libgiognutls.so"
if [ ! -f "$module" ]; then
    echo "linuxdeploy-plugin-webkit: $module isn't on this computer to copy (is glib-networking installed?)" >&2
    exit 1
fi
mkdir -p "$appdir/usr/lib/gio/modules"
install -m 755 "$module" "$appdir/usr/lib/gio/modules/libgiognutls.so"

# "name path" for each library one needs, its libraries' own included
needs() { ldd "$1" | sed -n -E 's/^[[:space:]]*([^[:space:]]+) => (\/.*) \(0x[0-9a-f]+\)$/\1 \2/p'; }
needed=$(needs "$module")
gio=$(printf '%s\n' "$needed" | sed -n 's/^libgio-2\.0\.so\.0 //p')
if [ -z "$gio" ]; then
    echo "linuxdeploy-plugin-webkit: $module doesn't say which libraries it needs" >&2
    exit 1
fi
# (What GLib needs, linuxdeploy has already copied or left to the computer running the app)
of_gio=$(needs "$gio" | cut -d ' ' -f 1)
while read -r name path; do
    case "$name" in
        # (p11-kit reads the computer's own settings and modules, so it has to be the computer's own)
        libp11-kit.so.*) continue ;;
    esac
    if grep -q -x -F -- "$name" <<< "$of_gio" || [ -e "$appdir/usr/lib/$name" ]; then
        continue
    fi
    install -m 755 "$path" "$appdir/usr/lib/$name"
done <<< "$needed"
echo "linuxdeploy-plugin-webkit: $module copied, so https sites load"
