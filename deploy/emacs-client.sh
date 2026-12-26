#!/bin/sh
# Deploy this checkout's Emacs client to the load directory.
#
# Emacs reads ~/Documents/projects/triage/emacs, and Syncthing carries that directory to the Mac.
# The checkout cannot follow master while another session holds uncommitted work. A deploy writes
# the client here instead of fast-forwarding it.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
src=$here/../emacs
dest=${1:-$HOME/Documents/projects/triage/emacs}
if [ "$(realpath "$src")" = "$(realpath "$dest")" ]; then
    exit 0
fi
mkdir -p "$dest"
cp -p "$src"/*.el "$dest"/
# A file the client dropped would otherwise stay in the load directory and on the Mac.
for file in "$dest"/*.el; do
    [ -e "$src/${file##*/}" ] || rm -f "$file"
done
rm -f "$dest"/*.elc
