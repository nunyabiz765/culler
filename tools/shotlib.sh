# Helpers for screenshot runs: a private Xvfb display, the app on Slint's
# software renderer, root-window screenshots and XTEST clicks/keys.
# Expects ROOT (repo), OUT (shot dir). LOG optional.
EXE=${CULLER_EXE:-$ROOT/target/release/culler}
N=${DISPLAY_NUM:-84}
LOG=${LOG:-/tmp/culler-shots.log}
start() {
  Xvfb ":$N" -screen 0 "${1}x24" -nolisten tcp >/dev/null 2>&1 & XPID=$!
  sleep 0.8
  env -u WAYLAND_DISPLAY DISPLAY=":$N" XDG_SESSION_TYPE=x11 SLINT_BACKEND=winit-software \
    "$EXE" "${@:2}" >>"$LOG" 2>&1 & APID=$!
  sleep "${WAIT:-4}"
}
stop() { kill $APID $XPID 2>/dev/null; wait $APID $XPID 2>/dev/null; }
shot() { sleep "${2:-1}"; DISPLAY=:$N import -window root "$OUT/$1.png"; }
x() { "$ROOT/tools/xclick.py" ":$N" "$@"; }
