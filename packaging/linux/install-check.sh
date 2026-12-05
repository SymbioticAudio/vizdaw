#!/usr/bin/env bash
# Usage: packaging/linux/install-check.sh <deb> <vizctl> <image>
#
# Checks a .deb on a clean system, in a throwaway container (--rm) of <image>
# (docker.io/library/ubuntu:24.04, :26.04): it installs the package with its
# Recommends; ldd finds every library the programs and Multi-Q link, and
# ldconfig every one they open at run time; xdg-mime knows a .dawproject.
# Then, as a normal user in a temporary home under Xvfb with VIZDAW_AUDIO=offline,
# <vizctl> (built in the package's image) launches the app, reads the
# document, takes a screenshot, checks WM_CLASS and quits it. Last it removes,
# reinstalls and purges the package and compares the whole home before and
# after: nothing in it may change. "== PASS" ends a good run; anything else
# exits non-zero, saying "FAIL:" and what.
# VIZDAW_CONTAINER_ENGINE=podman or docker picks the engine (default: podman,
# else docker). Nothing is installed outside the container.
set -euo pipefail
[[ $# -eq 3 ]] || { echo "usage: packaging/linux/install-check.sh <deb> <vizctl> <image>" >&2; exit 2; }
[[ -f "$1" ]] || { echo "install-check: no package at $1" >&2; exit 1; }
[[ -x "$2" ]] || { echo "install-check: no vizctl at $2" >&2; exit 1; }
case "${VIZDAW_CONTAINER_ENGINE:-}" in
    podman|docker) engine="$VIZDAW_CONTAINER_ENGINE" ;;
    "") if command -v podman >/dev/null; then engine=podman; else engine=docker; fi ;;
    *) echo "install-check: VIZDAW_CONTAINER_ENGINE must be podman or docker" >&2; exit 2 ;;
esac
command -v "$engine" >/dev/null || { echo "install-check: needs ${VIZDAW_CONTAINER_ENGINE:-podman or docker}" >&2; exit 1; }
deb="$(readlink -f "$1")"; vizctl="$(readlink -f "$2")"; image="$3"
"$engine" run --rm --init \
    -v "$deb:/pkg/$(basename "$deb"):ro" -v "$vizctl:/opt/check/vizctl:ro" \
    "$image" bash -c '
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
. /etc/os-release; echo "== $PRETTY_NAME, $(getconf GNU_LIBC_VERSION)"
apt-get update -qq
apt-get install -y -qq /pkg/*.deb >/tmp/apt.log 2>&1 || { tail -30 /tmp/apt.log; exit 1; }
echo "== installed: $(dpkg-query -W -f="\${Package} \${Version} \${Status}" vizdaw)"
grep -c "^Setting up" /tmp/apt.log | sed "s/^/   packages set up: /"
for p in mesa-vulkan-drivers pipewire xdg-desktop-portal shared-mime-info desktop-file-utils; do
    printf "   %-22s %s\n" "$p" "$(dpkg-query -W -f="\${Status}" "$p" 2>/dev/null || echo absent)"
done
apt-get install -y -qq xdg-utils libfile-mimeinfo-perl xvfb xauth x11-utils >/tmp/apt2.log 2>&1 || { tail -30 /tmp/apt2.log; exit 1; }

echo "== ldd"
for b in /usr/bin/vizdaw-gpui /usr/bin/vizdaw-scan /usr/bin/vizdaw-mcp /usr/lib/vizdaw/plugins/Multi-Q.clap; do
    if ldd "$b" | grep "not found"; then echo "FAIL: $b"; exit 1; fi
    echo "   $b: $(ldd "$b" | wc -l) libraries, none missing"
done
echo "== libraries opened at run time"
for so in libvulkan.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 libasound.so.2 \
    libX11.so.6 libXext.so.6 libXinerama.so.1 libXrandr.so.2 libXcursor.so.1 libXrender.so.1 libXss.so.1 libEGL.so.1 libwayland-egl.so.1 libpipewire-0.3.so.0; do
    if ldconfig -p | grep -q "[[:space:]]$so ("; then echo "   $so: present"; else echo "FAIL: $so missing"; exit 1; fi
done
ls /usr/share/vulkan/icd.d/ | sed "s/^/   vulkan icd: /"

echo "== xdg-mime"
useradd -m -s /bin/bash tester
mkdir -p /tmp/files && printf "PK\003\004 not really a zip" >/tmp/files/Song.dawproject && chmod -R a+rX /tmp/files
t="$(runuser -u tester -- xdg-mime query filetype /tmp/files/Song.dawproject)"
echo "   Song.dawproject: $t"
[ "$t" = application/x-dawproject ] || { echo "FAIL: filetype"; exit 1; }
echo "   default for it: $(runuser -u tester -- xdg-mime query default application/x-dawproject || true)"
grep -l "org.vizdaw.VizDAW" /usr/share/applications/mimeinfo.cache 2>/dev/null | sed "s/^/   in /" || echo "   (no mimeinfo.cache)"

echo "== launch"
home=/home/tester/vizhome
# The places the app keeps user data (F17), planted so the removal can be
# seen not to touch them.
runuser -u tester -- bash -c "mkdir -p ~/.local/share/vizdaw ~/.config/vizdaw ~/Music/VizDAW && echo kept >~/.local/share/vizdaw/planted && echo kept >~/.config/vizdaw/planted && echo kept >~/Music/VizDAW/planted"
cat >/tmp/run.sh <<"EOS"
set -euo pipefail
out="$(/opt/check/vizctl launch --app /usr/bin/vizdaw-gpui --home "$1" --env VIZDAW_AUDIO=offline)"
echo "   launch: $out"
sock="$1/ctl/vizdaw.sock"
v() { /opt/check/vizctl --socket "$sock" --timeout 60 "$@"; }
v state document | head -c 400; echo
v screenshot --out /tmp/shot.png | head -c 300; echo
ls -l /tmp/shot.png | sed "s/^/   /"
head -c 8 /tmp/shot.png | od -c | head -1 | sed "s/^/   png magic: /"
xwininfo -root -tree | grep -i "vizdaw" | head -5 | sed "s/^/   window: /"
xwininfo -root -tree | grep -q "\"org.vizdaw.VizDAW\" \"org.vizdaw.VizDAW\"" && echo "   WM_CLASS org.vizdaw.VizDAW: yes"
v quit --discard; echo
for i in $(seq 1 50); do pgrep -u "$(id -u)" -x vizdaw-gpui >/dev/null || break; sleep 0.2; done
pgrep -u "$(id -u)" -x vizdaw-gpui >/dev/null && { echo "FAIL: still running"; exit 1; } || echo "   quit: gone"
EOS
chmod a+r /tmp/run.sh
runuser -u tester -- xvfb-run -a -s "-screen 0 1600x1000x24" bash /tmp/run.sh "$home" || { echo "FAIL: launch"; tail -40 "$home/vizdaw.log" 2>/dev/null; exit 1; }
grep -iE "panic|error" "$home/vizdaw.log" | head -5 | sed "s/^/   log: /" || true

snap() { (cd /home/tester && find . -printf "%y %m %s %T@ %p\n" | sort; find . -type f -print0 | sort -z | xargs -0 md5sum); }
snap >/tmp/before
echo "   home: $(find /home/tester -type f | wc -l) files before removal"
echo "== remove"
dpkg-query -W -f="   before removal: \${Status}\n" vizdaw
apt-get remove -y vizdaw >/tmp/rm.log 2>&1 || { tail -20 /tmp/rm.log; exit 1; }
grep -E "^Removing|^Processing" /tmp/rm.log | sed "s/^/   /"
snap >/tmp/after-remove
# A package without conffiles is forgotten on removal, so purge is tried on
# a fresh install, after a reinstall over itself (as an upgrade does).
apt-get install -y -qq /pkg/*.deb >/tmp/re.log 2>&1 && apt-get install -y -qq --reinstall /pkg/*.deb >>/tmp/re.log 2>&1 || { tail -20 /tmp/re.log; exit 1; }
snap >/tmp/after-reinstall
apt-get purge -y vizdaw >/tmp/purge.log 2>&1 || { tail -20 /tmp/purge.log; exit 1; }
grep -E "^Removing|^Purging" /tmp/purge.log | sed "s/^/   /"
snap >/tmp/after-purge
if cmp -s /tmp/before /tmp/after-remove && cmp -s /tmp/before /tmp/after-reinstall && cmp -s /tmp/before /tmp/after-purge; then
    echo "   the home is untouched by remove, reinstall and purge ($(wc -l </tmp/before) lines compared)"
else
    echo "FAIL: the home changed"; diff /tmp/before /tmp/after-purge | head; exit 1
fi
if [ -e /usr/bin/vizdaw-gpui ] || [ -e /usr/share/vizdaw ] || [ -e /usr/lib/vizdaw ]; then echo "FAIL: files left"; exit 1; fi
echo "   /usr/bin/vizdaw-gpui, /usr/share/vizdaw and /usr/lib/vizdaw are gone"
echo "== PASS"
'
