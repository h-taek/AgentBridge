#!/bin/sh
# Installs the latest Ergane desktop app to /Applications.
#   curl -fsSL https://ergane.work/install.sh | sh
# The app keeps itself up to date after that. To uninstall, move it to the Trash.
set -eu

LATEST=https://github.com/h-taek/Ergane/releases/download/desktop-latest/latest.json
DEST=/Applications
# Only an app signed by the Ergane developer and notarized by Apple is installed.
SIGNER='anchor apple generic and certificate leaf[subject.OU] = "78Y9J3DDSN" and notarized'

fail() { echo "ergane: $1" >&2; exit 1; }

# The whole script is read before anything runs, so a dropped download does nothing.
main() {
  [ "$(uname -s)" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] ||
    fail 'the desktop app needs a Mac with Apple silicon'
  sw_vers -productVersion | awk -F. '{exit !($1>13 || ($1==13 && $2>=3))}' ||
    fail 'the desktop app needs macOS 13.3 or later'
  [ -w "$DEST" ] || fail "cannot write to $DEST. Run this from an administrator account"

  tmp=$(mktemp -d)
  new="$DEST/.Ergane.app.$$"
  trap 'rm -rf "$tmp" "$new"' EXIT
  trap 'exit 1' HUP INT TERM

  curl -fsSL "$LATEST" -o "$tmp/latest.json" || fail 'could not find the latest version'
  version=$(plutil -extract version raw -o - "$tmp/latest.json")
  url=$(plutil -extract platforms.darwin-aarch64.url raw -o - "$tmp/latest.json")

  echo "Downloading Ergane $version"
  curl -fL --progress-bar "$url" -o "$tmp/app.tar.gz" || fail 'the download failed'
  tar -xzf "$tmp/app.tar.gz" -C "$tmp"
  codesign --verify --deep --strict --check-notarization -R="$SIGNER" "$tmp/Ergane.app" ||
    fail 'the signature check failed. Nothing was installed'

  # Copy next to the old app first, so a failed copy leaves the old app in place.
  ditto "$tmp/Ergane.app" "$new"
  rm -rf "$DEST/Ergane.app"
  mv "$new" "$DEST/Ergane.app"

  echo "Installed Ergane $version in $DEST"
  if pgrep -xq ergane-desktop; then echo 'Restart Ergane to use this version'; else echo 'Open it with: open -a Ergane'; fi
}

main
