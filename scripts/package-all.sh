#!/usr/bin/env bash
#
# package-all.sh — Build and package native qBittorrent Client apps for every
# platform reachable from the current host:
#   - macOS    : .app bundle + ad-hoc codesign + .zip + drag-to-Applications .dmg
#                (Universal arm64+x86_64 via lipo when both targets are installed)
#   - iOS/iPad : XcodeGen + xcodebuild -> dist/ios/*.app (device & simulator)
#   - Windows  : x64 & arm64 .exe + .zip (via cargo-xwin / cargo-zigbuild / mingw)
#   - Linux    : amd64 & arm64 .tar.gz + .deb (native or via cargo-zigbuild)
#
set -euo pipefail

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

VERSION="0.2.0"
BUILD_NO="2"
APP_NAME="qBittorrent Client"
APP_SLUG="qBittorrent-Client"
BIN_NAME="qbittorrent-client"
DESKTOP_FILE="linux/qbittorrent-client.desktop"
INFO_PLIST="macos/Info.plist"
ICON_ICNS="icons/icon.icns"
ICON_PNG="icons/256x256.png"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${ROOT_DIR}/dist"
BUILD_DIR="${DIST_DIR}/.build"
STAGE_DIR="${BUILD_DIR}/stage"

OFFLINE="${OFFLINE:-0}"
CLEAN=0
ONLY=""

info() { printf '==> %s\n' "$*" >&2; }
ok()   { printf '  [ok] %s\n' "$*" >&2; }
warn() { printf '  [skip] %s\n' "$*" >&2; }
fail() { printf '  [error] %s\n' "$*" >&2; exit 1; }

ARTIFACTS=()
SKIPPED=()
MISSING=()

record()  { ARTIFACTS+=("$1|$2|$3"); }
skip()    { SKIPPED+=("$1|$2"); warn "$1 — $2"; }
missing() { MISSING+=("$1|$2"); }

human_size() {
	if [[ -d "$1" ]]; then
		du -sh "$1" | awk '{print $1}'
	else
		local bytes
		bytes="$(wc -c <"$1" | tr -d ' ')"
		awk -v b="$bytes" 'BEGIN{
			split("B KiB MiB GiB", u, " ");
			i = 1;
			while (b >= 1024 && i < 4) { b /= 1024; i++ }
			printf (i == 1 ? "%d %s" : "%.2f %s"), b, u[i];
		}'
	fi
}

while [[ $# -gt 0 ]]; do
	case "$1" in
		--offline) OFFLINE=1 ;;
		--clean)   CLEAN=1 ;;
		--only)    shift; ONLY="${1:-}" ;;
		--only=*)  ONLY="${1#--only=}" ;;
		*) fail "unknown argument: $1" ;;
	esac
	shift
done

if [[ "$OFFLINE" == "1" ]]; then
	export CARGO_NET_OFFLINE=true
	info "offline mode enabled"
fi

command -v cargo >/dev/null 2>&1 || fail "cargo not found on PATH"

if (( CLEAN )); then
	rm -rf "$DIST_DIR"
fi
mkdir -p "$DIST_DIR" "$BUILD_DIR" "$STAGE_DIR"

HOST_OS="$(uname -s)"
HOST_ARCH="$(uname -m)"
have() { command -v "$1" >/dev/null 2>&1; }

INSTALLED_TARGETS=""
if have rustup; then
	INSTALLED_TARGETS="$(rustup target list --installed 2>/dev/null || true)"
fi

have_target() {
	[[ -n "$INSTALLED_TARGETS" ]] || return 1
	printf '%s\n' "$INSTALLED_TARGETS" | grep -qxF "$1"
}

cargo_build() {
	local target="$1" runner="${2:-}"
	local -a args=(build --release --target "$target")
	if [[ "$OFFLINE" == "1" ]]; then args+=(--offline); fi
	if [[ -n "$runner" ]]; then
		if [[ "$runner" == zigbuild ]]; then args=(zigbuild "${args[@]:1}"); else args=("$runner" "${args[@]}"); fi
		info "cargo ${args[*]}"
		(cd "$ROOT_DIR" && cargo "${args[@]}")
	else
		info "cargo ${args[*]}"
		(cd "$ROOT_DIR" && cargo "${args[@]}")
	fi
}

release_bin() { printf '%s/target/%s/release/%s' "$ROOT_DIR" "$1" "$2"; }

# ---------------------------------------------------------------------------
# macOS (.app + .zip + .dmg)
# ---------------------------------------------------------------------------
assemble_app_bundle() {
	local bin="$1" arch_label="$2"
	local bundle="${DIST_DIR}/${APP_NAME}.app"

	rm -rf "$bundle"
	mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"

	cp "$bin" "$bundle/Contents/MacOS/$BIN_NAME"
	chmod +x "$bundle/Contents/MacOS/$BIN_NAME"
	cp "${ROOT_DIR}/${INFO_PLIST}" "$bundle/Contents/Info.plist"
	if [[ -f "${ROOT_DIR}/${ICON_ICNS}" ]]; then
		cp "${ROOT_DIR}/${ICON_ICNS}" "$bundle/Contents/Resources/icon.icns"
	fi
	printf 'APPL????' > "$bundle/Contents/PkgInfo"
	ok "assembled ${APP_NAME}.app ($arch_label)"
	printf '%s' "$bundle"
}

build_macos() {
	if [[ "$HOST_OS" != "Darwin" ]]; then
		skip "macOS" "host is $HOST_OS (macOS bundles require Darwin)"
		return 0
	fi

	local host_arch host_target
	case "$HOST_ARCH" in
		arm64|aarch64) host_arch="arm64";  host_target="aarch64-apple-darwin" ;;
		x86_64)        host_arch="x86_64"; host_target="x86_64-apple-darwin"  ;;
		*) skip "macOS" "unsupported arch $HOST_ARCH"; return 0 ;;
	esac

	cargo_build "$host_target"
	local primary_bin fat_bin arch_label
	primary_bin="$(release_bin "$host_target" "$BIN_NAME")"
	fat_bin="${BUILD_DIR}/macos/${BIN_NAME}"
	mkdir -p "$(dirname "$fat_bin")"
	arch_label="$host_arch"

	if [[ "$host_arch" == "arm64" ]] && have_target "x86_64-apple-darwin"; then
		cargo_build "x86_64-apple-darwin"
		local x86_bin
		x86_bin="$(release_bin "x86_64-apple-darwin" "$BIN_NAME")"
		lipo -create -output "$fat_bin" "$primary_bin" "$x86_bin"
		arch_label="universal"
		ok "created Universal (arm64 + x86_64) Mach-O binary"
	else
		if [[ "$host_arch" == "arm64" ]]; then
			missing "rustup target add x86_64-apple-darwin" "adds Intel slice for Universal macOS .app/.dmg"
		fi
		cp "$primary_bin" "$fat_bin"
	fi

	local bundle zip dmg staging
	bundle="$(assemble_app_bundle "$fat_bin" "$arch_label")"

	if have codesign; then
		codesign --force --deep --sign - "$bundle"
		ok "ad-hoc signed ${APP_NAME}.app"
	fi
	record "${APP_NAME}.app" "macos-${arch_label}" "$bundle"

	zip="${DIST_DIR}/${APP_SLUG}-${VERSION}-macos-${arch_label}.zip"
	rm -f "$zip"
	ditto -c -k --keepParent "$bundle" "$zip"
	record "$(basename "$zip")" "macos-${arch_label}" "$zip"
	ok "packaged $(basename "$zip")"

	dmg="${DIST_DIR}/${APP_SLUG}-${VERSION}-macos-${arch_label}.dmg"
	rm -f "$dmg"
	staging="${BUILD_DIR}/dmg-${arch_label}"
	rm -rf "$staging"
	mkdir -p "$staging"
	cp -R "$bundle" "$staging/"
	ln -s /Applications "$staging/Applications"
	if ! hdiutil create -volname "$APP_NAME" -srcfolder "$staging" -ov -format UDZO "$dmg" >/dev/null; then
		skip "macOS disk image" "disk image creation failed; app and ZIP available"
		rm -rf "$staging"
		return 0
	fi
	rm -rf "$staging"
	record "$(basename "$dmg")" "macos-${arch_label}" "$dmg"
	ok "packaged $(basename "$dmg")"
}

# ---------------------------------------------------------------------------
# iOS / iPadOS (XcodeGen + xcodebuild)
# ---------------------------------------------------------------------------
build_ios() {
	if [[ "$HOST_OS" != "Darwin" ]] || [[ ! -d "${ROOT_DIR}/ios" ]]; then
		skip "iOS/iPadOS" "requires macOS + ios/ directory"
		return 0
	fi

	if have xcodegen; then
		(cd "${ROOT_DIR}/ios" && xcodegen generate --quiet)
		ok "generated ios/QbitClient.xcodeproj via XcodeGen"
	else
		missing "brew install xcodegen" "generates ios/QbitClient.xcodeproj"
		skip "iOS/iPadOS" "xcodegen not installed"
		return 0
	fi

	if ! have_target "aarch64-apple-ios" && ! have_target "aarch64-apple-ios-sim"; then
		missing "rustup target add aarch64-apple-ios aarch64-apple-ios-sim" "compiles iOS & iPadOS device + simulator .app"
		skip "iOS/iPadOS" "Rust apple-ios targets not installed yet (Xcode project generated & ready)"
		return 0
	fi

	local dd="${BUILD_DIR}/ios-dd"
	mkdir -p "${DIST_DIR}/ios"

	if have_target "aarch64-apple-ios-sim"; then
		info "building iOS Simulator .app"
		if OFFLINE="$OFFLINE" xcodebuild -quiet \
			-project "${ROOT_DIR}/ios/QbitClient.xcodeproj" \
			-scheme QbitClient \
			-configuration Release \
			-sdk iphonesimulator \
			-destination 'generic/platform=iOS Simulator' \
			-derivedDataPath "$dd" \
			ARCHS="$HOST_ARCH" ONLY_ACTIVE_ARCH=NO build; then
			local simapp="$dd/Build/Products/Release-iphonesimulator/QbitClient.app"
			if [[ -d "$simapp" ]]; then
				rm -rf "${DIST_DIR}/ios/QbitClient-Simulator.app"
				cp -R "$simapp" "${DIST_DIR}/ios/QbitClient-Simulator.app"
				record "ios/QbitClient-Simulator.app" "ios-simulator" "${DIST_DIR}/ios/QbitClient-Simulator.app"
			fi
		fi
	fi

	if have_target "aarch64-apple-ios"; then
		info "building iOS Device .app (unsigned)"
		if OFFLINE="$OFFLINE" xcodebuild -quiet \
			-project "${ROOT_DIR}/ios/QbitClient.xcodeproj" \
			-scheme QbitClient \
			-configuration Release \
			-sdk iphoneos \
			-destination 'generic/platform=iOS' \
			-derivedDataPath "$dd" \
			CODE_SIGNING_ALLOWED=NO build; then
			local devapp="$dd/Build/Products/Release-iphoneos/QbitClient.app"
			if [[ -d "$devapp" ]]; then
				rm -rf "${DIST_DIR}/ios/QbitClient-Device.app"
				cp -R "$devapp" "${DIST_DIR}/ios/QbitClient-Device.app"
				record "ios/QbitClient-Device.app" "ios-arm64" "${DIST_DIR}/ios/QbitClient-Device.app"
			fi
		fi
	fi
}

# ---------------------------------------------------------------------------
# Windows (x64 / arm64)
# ---------------------------------------------------------------------------
build_windows() {
	local built=0
	for t in x86_64-pc-windows-msvc aarch64-pc-windows-msvc x86_64-pc-windows-gnu; do
		have_target "$t" || continue
		local runner=""
		case "$t" in
			*-msvc)
				if have cargo-xwin; then runner="xwin"
				elif have cargo-zigbuild; then runner="zigbuild"
				elif [[ "$HOST_OS" == MINGW* || "$HOST_OS" == MSYS* || "$HOST_OS" == Windows_NT ]]; then runner=""
				else continue; fi
				;;
			*-gnu)
				if have x86_64-w64-mingw32-gcc; then runner=""
				elif have cargo-zigbuild; then runner="zigbuild"
				else continue; fi
				;;
		esac

		if cargo_build "$t" "$runner"; then
			local exe arch_label stage zip
			exe="$(release_bin "$t" "${BIN_NAME}.exe")"
			[[ -f "$exe" ]] || continue
			arch_label="${t%%-*}"
			[[ "$arch_label" == "x86_64" ]] && arch_label="x64"
			[[ "$arch_label" == "aarch64" ]] && arch_label="arm64"
			stage="${STAGE_DIR}/win-${arch_label}"
			rm -rf "$stage" && mkdir -p "$stage"
			cp "$exe" "$stage/${BIN_NAME}.exe"
			[[ -f "${ROOT_DIR}/icons/icon.ico" ]] && cp "${ROOT_DIR}/icons/icon.ico" "$stage/"
			zip="${DIST_DIR}/${APP_SLUG}-${VERSION}-windows-${arch_label}.zip"
			(cd "$stage" && zip -qry "$zip" .)
			record "$(basename "$zip")" "windows-${arch_label}" "$zip"
			built=1
		fi
	done

	if (( ! built )); then
		missing "cargo install cargo-xwin && rustup target add x86_64-pc-windows-msvc" "cross-compiles native Windows x64/ARM64 .exe from macOS"
		skip "Windows" "Windows cross-linker (cargo-xwin / mingw-w64) not installed on this host"
	fi
}

# ---------------------------------------------------------------------------
# Linux (amd64 / arm64 .tar.gz + .deb)
# ---------------------------------------------------------------------------
build_linux() {
	local built=0
	for pair in "x86_64-unknown-linux-gnu:amd64" "aarch64-unknown-linux-gnu:arm64"; do
		local t="${pair%%:*}" arch_label="${pair##*:}"
		local runner=""
		if [[ "$HOST_OS" == "Linux" ]]; then
			have_target "$t" || continue
		elif have cargo-zigbuild && have_target "$t"; then
			runner="zigbuild"
		else
			continue
		fi

		if cargo_build "$t" "$runner"; then
			local bin pkgdir tgz debroot deb
			bin="$(release_bin "$t" "$BIN_NAME")"
			[[ -f "$bin" ]] || continue
			pkgdir="${STAGE_DIR}/linux-${arch_label}/pkg"
			rm -rf "$pkgdir"
			mkdir -p "$pkgdir/usr/bin" "$pkgdir/usr/share/applications" "$pkgdir/usr/share/icons/hicolor/256x256/apps"
			install -m 0755 "$bin" "$pkgdir/usr/bin/${BIN_NAME}"
			cp "${ROOT_DIR}/${DESKTOP_FILE}" "$pkgdir/usr/share/applications/${BIN_NAME}.desktop"
			cp "${ROOT_DIR}/${ICON_PNG}" "$pkgdir/usr/share/icons/hicolor/256x256/apps/${BIN_NAME}.png"

			tgz="${DIST_DIR}/${APP_SLUG}-${VERSION}-linux-${arch_label}.tar.gz"
			tar -czf "$tgz" -C "$pkgdir" .
			record "$(basename "$tgz")" "linux-${arch_label}" "$tgz"

			debroot="${STAGE_DIR}/linux-${arch_label}/deb"
			rm -rf "$debroot" && mkdir -p "$debroot/DEBIAN"
			cp -R "$pkgdir/usr" "$debroot/"
			cat > "$debroot/DEBIAN/control" <<EOF
Package: qbittorrent-client
Version: ${VERSION}-${BUILD_NO}
Section: net
Priority: optional
Architecture: ${arch_label}
Depends: libc6, libx11-6, libx11-xcb1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, fontconfig
Maintainer: qBittorrent Client <noreply@local>
Description: Native CPU-rendered qBittorrent WebUI client
EOF
			deb="${DIST_DIR}/${APP_SLUG}_${VERSION}_${arch_label}.deb"
			if have dpkg-deb; then
				dpkg-deb --build --root-owner-group "$debroot" "$deb" >/dev/null
				record "$(basename "$deb")" "linux-${arch_label}" "$deb"
			elif have ar; then
				local tmp="${STAGE_DIR}/linux-${arch_label}/ar"
				rm -rf "$tmp" && mkdir -p "$tmp"
				printf '2.0\n' > "$tmp/debian-binary"
				tar -czf "$tmp/control.tar.gz" -C "$debroot/DEBIAN" .
				tar -czf "$tmp/data.tar.gz" -C "$debroot" ./usr
				(cd "$tmp" && ar rc "$deb" debian-binary control.tar.gz data.tar.gz)
				record "$(basename "$deb")" "linux-${arch_label}" "$deb"
			fi
			built=1
		fi
	done

	if (( ! built )); then
		missing "cargo install cargo-zigbuild && brew install zig && rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu" "cross-compiles Linux amd64/arm64 .deb & .tar.gz from macOS"
		skip "Linux" "Linux cross-linker (cargo-zigbuild + zig) not installed on this host"
	fi
}

case "${ONLY:-all}" in
	all)     build_macos; build_ios; build_windows; build_linux ;;
	macos)   build_macos ;;
	ios)     build_ios ;;
	windows) build_windows ;;
	linux)   build_linux ;;
	*) fail "unknown --only target: $ONLY" ;;
esac

rm -rf "$BUILD_DIR"

printf '\n===============================================================================\n'
printf ' %s %s — Native Package Summary\n' "$APP_NAME" "$VERSION"
printf '===============================================================================\n'
if (( ${#ARTIFACTS[@]} )); then
	printf '%-48s %-16s %s\n' "ARTIFACT" "PLATFORM" "SIZE"
	printf '%-48s %-16s %s\n' "------------------------------------------------" "----------------" "--------"
	for entry in "${ARTIFACTS[@]}"; do
		IFS='|' read -r name platform path <<<"$entry"
		printf '%-48s %-16s %s\n' "$name" "$platform" "$(human_size "$path")"
	done
fi
printf '===============================================================================\n'

if (( ${#MISSING[@]} )); then
	printf '\nTo cross-compile remaining targets locally from macOS:\n'
	seen_tools=""
	for entry in "${MISSING[@]}"; do
		IFS='|' read -r tool why <<<"$entry"
		case "$seen_tools" in
			*"|$tool|"*) continue ;;
		esac
		seen_tools="${seen_tools}|${tool}|"
		printf '  • %s\n      (%s)\n' "$tool" "$why"
	done
fi
