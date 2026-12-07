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
