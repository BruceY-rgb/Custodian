#!/bin/sh
# Gives the local verification bundle a stable code identity.
#
# An unsigned Tauri build is only linker-signed. Its identifier and designated
# requirement both embed a hash of the binary, so macOS treats every rebuild as a
# different app and asks again for each folder the person already allowed. This
# re-signs ad hoc with a fixed identifier and an identifier-only requirement, so
# one approval carries across rebuilds. It does not sign, notarize or trust the
# app, and changes no system security setting.
set -eu
app="${1:-src-tauri/target/release/bundle/macos/Custodian.app}"
id="local.custodian.m1"
[ -d "$app" ] || { echo "找不到 $app，请先构建" >&2; exit 1; }
codesign --force --deep --sign - --identifier "$id" \
  --requirements "=designated => identifier \"$id\"" "$app"
codesign --verify --deep --strict "$app"
codesign -d -r- "$app" 2>&1 | grep designated
