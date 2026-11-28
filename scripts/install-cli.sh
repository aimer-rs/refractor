#!/bin/sh
# Installs the `refractor` command, and `refrac` as a shorter name for it, so Refractor opens from
# the terminal:  refractor .   or   refrac /path/to/project
#
#   scripts/install-cli.sh                    into ~/.local/bin (no sudo needed)
#   scripts/install-cli.sh --bin-dir DIR      into DIR, e.g. /usr/local/bin
#   scripts/install-cli.sh --uninstall        removes both again
#
# It copies the launcher, so the checkout can move or go away. An existing `refractor` or `refrac`
# that this script did not install is never overwritten.
set -eu

MARKER='refractor-cli-launcher'
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
bin_dir=${BIN_DIR:-$HOME/.local/bin}
uninstall=0

while [ $# -gt 0 ]; do
    case "$1" in
    --bin-dir)
        [ $# -ge 2 ] || { echo "install-cli: --bin-dir needs a folder" >&2; exit 2; }
        bin_dir=$2
        shift 2
        ;;
    --uninstall) uninstall=1; shift ;;
    -h | --help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "install-cli: unknown option $1" >&2; exit 2 ;;
    esac
done

main="$bin_dir/refractor"
alias_path="$bin_dir/refrac"

# True when $1 is something this script installed: the launcher, or the alias pointing at it.
is_ours() {
    if [ -L "$1" ]; then
        [ "$(readlink "$1")" = refractor ]
    else
        [ -f "$1" ] && grep -q "$MARKER" "$1"
    fi
}

if [ "$uninstall" -eq 1 ]; then
    for path in "$main" "$alias_path"; do
        if [ ! -e "$path" ] && [ ! -L "$path" ]; then
            continue
        elif is_ours "$path"; then
            rm -- "$path"
            echo "removed $path"
        else
            echo "left $path alone: it was not installed by this script" >&2
        fi
    done
    exit 0
fi

for path in "$main" "$alias_path"; do
    if { [ -e "$path" ] || [ -L "$path" ]; } && ! is_ours "$path"; then
        echo "install-cli: $path exists and was not installed by this script; remove it first" >&2
        exit 1
    fi
done

mkdir -p -- "$bin_dir"
cp -- "$here/refractor" "$main"
chmod 755 "$main"
# Relative, so the pair can be moved together.
ln -sfn refractor "$alias_path"
echo "installed $main"
echo "installed $alias_path -> refractor"

case ":$PATH:" in
*":$bin_dir:"*) ;;
*)
    echo
    echo "$bin_dir is not on your PATH. Add it:"
    echo "  fish:     fish_add_path $bin_dir"
    echo "  zsh/bash: echo 'export PATH=\"$bin_dir:\$PATH\"' >> ~/.zshrc"
    ;;
esac
