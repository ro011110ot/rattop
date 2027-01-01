#!/bin/sh
# Installs rattop with an icon and an entry in the start menu.
set -eu

usage() {
  cat <<'END'
Usage: ./install.sh [OPTIONS]

Installs rattop for the current user, with an icon and an entry in the start menu.
In a release archive it installs the finished program, in a clone it builds it first.

Options:
  --menu-only     Only the icon and the menu entry, for a rattop that is installed already
  --system        For all users, in /usr/local; needs root
  --prefix DIR    Install in DIR instead of ~/.local
  --uninstall     Remove what this script installed; with --menu-only, keep the program
  -h, --help      Show this help
END
}

say() { printf '%s\n' "$*"; }
fail() {
  printf 'install.sh: %s\n' "$*" >&2
  exit 1
}

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
prefix=
menu_only=false
uninstall=false

while [ $# -gt 0 ]; do
  case $1 in
    --menu-only) menu_only=true ;;
    --system) prefix=/usr/local ;;
    --prefix)
      [ $# -ge 2 ] || fail "--prefix needs a directory"
      prefix=$2
      shift
      ;;
    --uninstall) uninstall=true ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) fail "unknown option $1, see --help" ;;
  esac
  shift
done

[ "$(uname -s)" = Linux ] || fail "rattop only runs on Linux"
if [ -n "$prefix" ]; then
  data=$prefix/share
else
  prefix=$HOME/.local
  data=${XDG_DATA_HOME:-$HOME/.local/share}
fi
case $prefix in
  /*) ;;
  *) fail "the directory must be an absolute path: $prefix" ;;
esac

program=$prefix/bin/rattop
entry=$data/applications/rattop.desktop
icons=$data/icons/hicolor
sizes='16 24 32 48 64 128 256 512'

# Desktops notice new files alone, but an old icon cache would hide the new icons. Only
# update one that exists already.
refresh() {
  if [ -f "$icons/icon-theme.cache" ] && command -v gtk-update-icon-cache > /dev/null; then
    gtk-update-icon-cache -q -t -f "$icons" 2> /dev/null || true
  fi
}

if $uninstall; then
  rm -f "$entry" "$icons/scalable/apps/rattop.svg"
  for size in $sizes; do
    rm -f "$icons/${size}x$size/apps/rattop.png"
  done
  refresh
  say "Removed the menu entry and the icons."
  if ! $menu_only && [ -e "$program" ]; then
    rm -f "$program"
    say "Removed $program"
  fi
  say "Your settings in ~/.config/rattop are still there."
  exit 0
fi

if $menu_only; then
  # The program of this prefix first, else the one that the shell finds.
  if [ ! -x "$program" ]; then
    program=$(command -v rattop) || fail "rattop is not installed; run this without --menu-only"
  fi
else
  if [ -f "$here/rattop" ]; then
    built=$here/rattop
  elif [ -f "$here/Cargo.toml" ]; then
    command -v cargo > /dev/null || fail "building needs Rust, see https://rustup.rs"
    say "Building rattop, this takes a few minutes ..."
    (cd "$here" && cargo build --locked --release --target-dir "$here/target")
    built=$here/target/release/rattop
  else
    fail "found neither the program nor its source code next to this script"
  fi
  capability=
  if [ -e "$program" ] && command -v getcap > /dev/null; then
    capability=$(getcap "$program")
  fi
  # install replaces the file, so a rattop that is running now is not disturbed.
  install -Dm755 "$built" "$program"
  say "Installed $program"
  if [ -n "$capability" ]; then
    say "The new file has lost cap_perfmon. To allow it again:"
    say "  sudo setcap cap_perfmon+ep '$program'"
  fi
fi

# The full path, because desktops often do not have ~/.local/bin or ~/.cargo/bin in PATH.
case $program in
  *[!A-Za-z0-9/._+@\ -]*) fail "cannot write this path to a menu entry: $program" ;;
esac
mkdir -p "$data/applications"
sed -e "s|^Exec=.*|Exec=\"$program\"|" -e "s|^TryExec=.*|TryExec=$program|" \
  "$here/packaging/linux/rattop.desktop" > "$entry.new"
chmod 644 "$entry.new"
for size in $sizes; do
  install -Dm644 "$here/assets/icons/rattop-$size.png" "$icons/${size}x$size/apps/rattop.png"
done
install -Dm644 "$here/assets/icons/rattop.svg" "$icons/scalable/apps/rattop.svg"
# Renaming also changes the time of the directory. KDE looks only at that, and would go on
# using the old path after a change inside the file.
mv -f "$entry.new" "$entry"
refresh
say "Installed the menu entry: $entry"

if ! $menu_only; then
  found=$(command -v rattop || true)
  if [ -z "$found" ]; then
    say "To start it in a terminal by its name, add $prefix/bin to your PATH."
  elif [ "$found" != "$program" ]; then
    say "Note: in a terminal, 'rattop' still starts $found"
  fi
fi
