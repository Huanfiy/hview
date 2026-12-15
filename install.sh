#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
./build.sh
bin=$HOME/.local/bin/hview
desktop=$HOME/.local/share/applications/hview.desktop
icon=$HOME/.local/share/icons/hicolor/scalable/apps/hview.svg
install -Dm755 "${CARGO_TARGET_DIR:-target}/release/hview" "$bin"
install -Dm644 assets/hview.svg "$icon"
mkdir -p -- "${desktop%/*}"
# xdg-mime passes the first Exec token, including quotes, directly to which.
exec_path=$bin
if [[ $bin == *[[:space:]]* ]]; then exec_path="\"$bin\""; fi
printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=hview' 'Comment=View local images and videos' \
    'Comment[zh_CN]=快速查看图片和视频' "Exec=$exec_path %F" "Icon=$icon" 'Terminal=false' \
    'Categories=Graphics;Viewer;' 'StartupWMClass=hview' \
    'MimeType=image/jpeg;image/png;image/apng;image/vnd.mozilla.apng;image/webp;image/gif;image/svg+xml;image/bmp;image/tiff;image/vnd.microsoft.icon;image/x-icon;image/avif;image/heif;image/heic;video/mp4;video/x-m4v;video/webm;video/x-matroska;video/quicktime;video/mpeg;video/vnd.avi;video/x-msvideo;video/ogg;video/x-theora+ogg;video/x-ms-wmv;video/x-flv;video/mp2t;' > "$desktop"
if command -v update-desktop-database >/dev/null; then update-desktop-database "${desktop%/*}"; fi
printf 'Installed %s, %s and %s. No default handlers changed.\n' "$bin" "$desktop" "$icon"
