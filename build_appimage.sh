#!/usr/bin/env bash
# VoxCtr AppImage Compilation Script
#
# Automates the entire compilation, packaging, and bundling pipeline
# to produce a fully portable standalone AppImage in the workspace root.

set -euo pipefail

# Parse command line options
FORCE_CPU_FLAG=false
FORCE_VULKAN_FLAG=false
# WebGPU (ONNX Runtime's GPU provider) accelerates Moonshine and Parakeet; the
# Vulkan backend alone only accelerates whisper.cpp. "auto" turns it on when the
# build host's glibc can run Dawn (see below), --webgpu / --no-webgpu override.
WEBGPU_MODE=auto
# --audiocpp-server=PATH (or AUDIOCPP_SERVER=PATH) bundles an audiocpp_server
# you built yourself, e.g. from the reverb-tts branch so Reverb-TTS works with
# no setting. It is linked against this machine's glibc, so the AppImage then
# runs only on systems at least as new as this one; release builds never set it.
BUNDLE_AUDIOCPP_SERVER="${AUDIOCPP_SERVER:-}"
for arg in "$@"; do
    case "$arg" in
        --audiocpp-server=*) BUNDLE_AUDIOCPP_SERVER="${arg#--audiocpp-server=}" ;;
        --cpu) FORCE_CPU_FLAG=true ;;
        --vulkan) FORCE_VULKAN_FLAG=true ;;
        --webgpu) WEBGPU_MODE=on ;;
        --no-webgpu) WEBGPU_MODE=off ;;
    esac
done
if [ -n "$BUNDLE_AUDIOCPP_SERVER" ]; then
    BUNDLE_AUDIOCPP_SERVER="${BUNDLE_AUDIOCPP_SERVER/#\~/$HOME}"
    if [ ! -x "$BUNDLE_AUDIOCPP_SERVER" ] || [ -d "$BUNDLE_AUDIOCPP_SERVER" ]; then
        echo "--audiocpp-server: $BUNDLE_AUDIOCPP_SERVER is not an executable file" >&2
        exit 1
    fi
    BUNDLE_AUDIOCPP_SERVER="$(cd "$(dirname "$BUNDLE_AUDIOCPP_SERVER")" && pwd)/$(basename "$BUNDLE_AUDIOCPP_SERVER")"
fi

# ── Colors ───────────────────────────────────────────────────────────────────
RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'
BLUE='\033[0;34m'; BOLD='\033[1m'; NC='\033[0m'

ok()   { echo -e "  ${GREEN}[OK]${NC}   $*"; }
warn() { echo -e "  ${YELLOW}[WARN]${NC}  $*"; }
info() { echo -e "  ${BLUE}[*]${NC}    $*"; }
fail() { echo -e "  ${RED}[FAIL]${NC}  $*"; }
step() { echo -e "\n${BOLD}── $* ──────────────────────────────────────────${NC}"; }

# ══════════════════════════════════════════════════════════════════════════════
# 1. Verification of appimagetool Wrapper
# ══════════════════════════════════════════════════════════════════════════════
step "Checking AppImage Compiler Toolchain"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

# Parse application metadata from tauri.conf.json
TAURI_CONF="src-tauri/tauri.conf.json"
if [ ! -f "$TAURI_CONF" ]; then
    fail "Could not find Tauri configuration file at $TAURI_CONF"
    exit 1
fi

if command -v jq &>/dev/null; then
    APP_NAME=$(jq -r '.productName' "$TAURI_CONF")
    APP_VERSION=$(jq -r '.version' "$TAURI_CONF")
else
    APP_NAME=$(grep -oP '"productName":\s*"\K[^"]+' "$TAURI_CONF" || echo "VoxCtr")
    APP_VERSION=$(grep -oP '"version":\s*"\K[^"]+' "$TAURI_CONF" || echo "0.1.0")
fi

# Ensure the raw binary is renamed
if [ -f "./appimagetool" ] && [ ! -f "./appimagetool.bin" ]; then
    info "Found raw appimagetool binary. Restructuring into wrapper setup..."
    mv appimagetool appimagetool.bin
    chmod +x appimagetool.bin
fi

# appimagetool.bin is not committed to the repo (it is a 15 MB third-party
# binary); fetch it on demand, the same way scripts/fetch-uruntime.sh fetches
# the AppImage runtime.
#
# A file merely existing isn't enough to trust it: a leftover copy from before
# this file was untracked (or an interrupted download) can be zero-length or
# truncated. Running that fails with `execve` returning ENOEXEC, which bash
# then "helpfully" reinterprets as a shell script — producing a baffling
# "Argument list too long" instead of a clear "this isn't a valid binary".
# Checking it here means a stale/corrupt copy heals itself on the next run.
if [ -f "./appimagetool.bin" ] && ! file -b "./appimagetool.bin" | grep -q 'ELF 64-bit.*x86-64'; then
    warn "./appimagetool.bin exists but is not a valid x86-64 ELF binary. Refetching..."
    rm -f "./appimagetool.bin"
fi

if [ ! -f "./appimagetool.bin" ]; then
    info "appimagetool.bin not found locally. Fetching it..."
    "$ROOT_DIR/scripts/fetch-appimagetool.sh" "$ROOT_DIR/appimagetool.bin"
fi

# Create the wrapper script
info "Creating headless FUSE-bypass wrapper script..."
cat > ./appimagetool <<'EOF'
#!/usr/bin/env bash
export QT_QPA_PLATFORM=offscreen
exec "$(dirname "$0")/appimagetool.bin" --appimage-extract-and-run "$@"
EOF
chmod +x ./appimagetool

# Verify unsquashfs is installed (required for FUSE-less extraction of AppImage builders)
if ! command -v unsquashfs &>/dev/null; then
    fail "The 'unsquashfs' utility is not installed on your system!"
    info "Building or running AppImages in FUSE-less mode requires squashfs-tools."
    info "👉 Please run './install.sh' to install it automatically, or run:"
    info "   - Arch:   sudo pacman -S squashfs-tools"
    info "   - Ubuntu: sudo apt install squashfs-tools"
    info "   - Fedora: sudo dnf install squashfs-tools"
    echo ""
    exit 1
fi

# Verify npm is installed (required for Svelte/Vite frontend assets)
if ! command -v npm &>/dev/null; then
    fail "The Node Package Manager 'npm' is not installed on your system!"
    info "Building the Svelte frontend requires Node.js and npm."
    info "👉 Please install it via your package manager:"
    info "   - Arch:   sudo pacman -S npm"
    info "   - Ubuntu: sudo apt install npm"
    info "   - Fedora: sudo dnf install npm"
    echo ""
    exit 1
fi

# Verify cargo is installed and functional
if ! command -v cargo &>/dev/null || ! cargo --version &>/dev/null; then
    # If cargo is missing or not functional, check if rustup is available to configure it
    if command -v rustup &>/dev/null; then
        info "rustup is installed but no default toolchain is configured."
        info "Attempting to initialize rustup stable toolchain..."
        rustup default stable || true
        if [ -f "$HOME/.cargo/env" ]; then
            source "$HOME/.cargo/env" || true
        fi
    fi

    # Check cargo again after trying to initialize
    if ! command -v cargo &>/dev/null || ! cargo --version &>/dev/null; then
        fail "The Rust compiler toolchain 'cargo' is not installed or not configured on your system!"
        info "Building the Tauri application requires Cargo and the Rust toolchain."
        info "👉 Please install it via rustup (recommended) or your package manager:"
        info "   - rustup (Recommended): curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
        info "   - Arch:   sudo pacman -S rustup && rustup default stable"
        info "   - Ubuntu: sudo apt install cargo"
        info "   - Fedora: sudo dnf install cargo"
        echo ""
        exit 1
    fi
fi

# Verify cmake is installed (required for whisper-rs compilation)
if ! command -v cmake &>/dev/null; then
    fail "The 'cmake' build tool is not installed on your system!"
    info "Building the application requires CMake to compile whisper-rs."
    info "👉 Please install it via your package manager:"
    info "   - Arch:   sudo pacman -S cmake"
    info "   - Ubuntu: sudo apt install cmake"
    info "   - Fedora: sudo dnf install cmake"
    echo ""
    exit 1
fi

ok "AppImage toolchain wrapper is verified and ready."

# ══════════════════════════════════════════════════════════════════════════════
# 2. Build Frontend (Vite / Svelte)
# ══════════════════════════════════════════════════════════════════════════════
step "Building Svelte Frontend Assets"

if [ ! -d "node_modules" ]; then
    info "Installing frontend node packages..."
    npm install
fi

info "Compiling frontend bundle..."
npm run build
ok "Frontend compiled successfully."

# ══════════════════════════════════════════════════════════════════════════════
# 3. Compile & Bundle Tauri / Rust App
# ══════════════════════════════════════════════════════════════════════════════
step "Compiling & Packaging Tauri Application"

# Inject our root folder into PATH so Tauri's bundler uses our wrapper
export PATH="$ROOT_DIR:$PATH"
export QT_QPA_PLATFORM=offscreen
export APPIMAGE_EXTRACT_AND_RUN=1
export NO_STRIP=true

# Baked into the binary and reported by `./VoxCtrl-....AppImage --version`, so
# a built AppImage can always say which commit it came from. `-dirty` marks a
# build made with uncommitted changes, which is the normal case when testing a
# fix before pushing it.
if command -v git &>/dev/null && git -C "$ROOT_DIR" rev-parse --git-dir &>/dev/null; then
    VOXCTRL_BUILD_SHA="$(git -C "$ROOT_DIR" rev-parse --short HEAD 2>/dev/null || echo unknown)"
    if ! git -C "$ROOT_DIR" diff --quiet HEAD 2>/dev/null; then
        VOXCTRL_BUILD_SHA="${VOXCTRL_BUILD_SHA}-dirty"
    fi
    export VOXCTRL_BUILD_SHA
    info "Build stamp: $VOXCTRL_BUILD_SHA"
fi

# Check if an NVIDIA GPU is present on the system
HAS_NVIDIA_GPU=false
if command -v nvidia-smi &>/dev/null && nvidia-smi &>/dev/null; then
    HAS_NVIDIA_GPU=true
fi

# Detect if CUDA toolkit is present (only used to warn/explain behavior to the user)
CUDA_FOUND=false
if [ -d "/opt/cuda" ] || [ -d "/usr/local/cuda" ]; then
    CUDA_FOUND=true
fi

# Check if Vulkan development headers are installed (required to compile ggml-vulkan)
HAS_VULKAN_HEADERS=false
if echo "#include <vulkan/vulkan.h>" | cc -E - &>/dev/null; then
    HAS_VULKAN_HEADERS=true
fi

detect_pkg_manager() {
    if command -v pacman &>/dev/null;    then echo "pacman"
    elif command -v apt-get &>/dev/null; then echo "apt"
    elif command -v dnf &>/dev/null;     then echo "dnf"
    elif command -v zypper &>/dev/null;  then echo "zypper"
    else                                      echo "unknown"
    fi
}

install_vulkan_deps() {
    local PKG_MGR
    PKG_MGR=$(detect_pkg_manager)
    info "Installing Vulkan build dependencies (requires sudo)..."
    case "$PKG_MGR" in
        apt)
            sudo apt-get update -y
            sudo apt-get install -y libvulkan-dev shaderc
            ;;
        pacman)
            sudo pacman -S --noconfirm --needed vulkan-headers shaderc
            ;;
        dnf)
            sudo dnf install -y vulkan-headers shaderc
            ;;
        zypper)
            sudo zypper install -y vulkan-headers shaderc
            ;;
        *)
            fail "Unable to auto-install Vulkan dependencies for package manager: $PKG_MGR"
            info "👉 Please install Vulkan headers (e.g. libvulkan-dev) and shaderc (glslc) manually."
            exit 1
            ;;
    esac
}

# Determine build mode (default: vulkan)
BUILD_MODE="vulkan"
if [ "$FORCE_CPU_FLAG" = "true" ] || [ "${FORCE_CPU:-0}" = "1" ]; then
    BUILD_MODE="cpu"
else
    BUILD_MODE="vulkan"
    
    # Check if we need to install dependencies
    if ! command -v glslc &>/dev/null || [ "$HAS_VULKAN_HEADERS" = false ]; then
        info "Vulkan compiler (glslc) or development headers (vulkan/vulkan.h) are missing."
        install_vulkan_deps
        
        # Re-verify after installation attempt
        HAS_VULKAN_HEADERS=false
        if echo "#include <vulkan/vulkan.h>" | cc -E - &>/dev/null; then
            HAS_VULKAN_HEADERS=true
        fi
        
        if ! command -v glslc &>/dev/null || [ "$HAS_VULKAN_HEADERS" = false ]; then
            fail "Vulkan build requirements (glslc and vulkan/vulkan.h) are still missing after package installation attempt."
            exit 1
        fi
    fi
fi

# The prebuilt ONNX Runtime WebGPU build links Dawn (libwebgpu_dawn.so), which
# is built against glibc 2.38 and libstdc++ from GCC 13. It is a NEEDED library
# of the app binary, so on a host older than that the whole app would fail to
# start — not just the GPU path. Build hosts with a glibc below 2.38 (Ubuntu
# 22.04, Debian 12) therefore produce the Vulkan-only AppImage unless forced.
WEBGPU=false
HOST_GLIBC="$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')"
glibc_ok=false
if [ -n "$HOST_GLIBC" ] && [ "$(printf '%s\n2.38\n' "$HOST_GLIBC" | sort -V | head -n1)" = "2.38" ]; then
    glibc_ok=true
fi
if [ "$BUILD_MODE" = "vulkan" ]; then
    case "$WEBGPU_MODE" in
        on)   WEBGPU=true ;;
        auto) if [ "$glibc_ok" = true ]; then WEBGPU=true; else
                  warn "Host glibc ${HOST_GLIBC:-unknown} is older than 2.38; building without WebGPU (Moonshine/Parakeet stay on the CPU). Use --webgpu to force."
              fi ;;
    esac
fi

# The prebuilt ONNX Runtime that ort fetches (1.31) is itself built against
# glibc 2.38 and GCC 13's libstdc++, WebGPU or not, so on an older host it does
# not even link. There, link Microsoft's own libonnxruntime.so.1 (glibc 2.28)
# dynamically and bundle it, as the ubuntu-22.04 release build does.
ORT_SHARED_LIB=""
if [ "$glibc_ok" = false ] && [ "$WEBGPU" = false ]; then
    info "Host glibc ${HOST_GLIBC:-unknown} is older than 2.38; using Microsoft's ONNX Runtime shared library..."
    ort_dir="$ROOT_DIR/target/onnxruntime-linux"
    "$ROOT_DIR/scripts/fetch-onnxruntime-linux.sh" "$ort_dir"
    export ORT_LIB_PATH="$ort_dir" ORT_PREFER_DYNAMIC_LINK=1
    export LD_LIBRARY_PATH="$ort_dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    ORT_SHARED_LIB="$ort_dir/libonnxruntime.so.1"
fi

info "Running Tauri release compiler with headless PATH..."
# Set up a cleanup trap to restore /usr/lib/insync if it was hidden
cleanup() {
    if [ -d "/tmp/insync-build-temp" ]; then
        info "Restoring /usr/lib/insync..."
        sudo mv /tmp/insync-build-temp /usr/lib/insync || true
    fi
}
trap cleanup EXIT

# Temporarily hide /usr/lib/insync to prevent linuxdeploy from scanning it
# by moving it completely outside of the /usr/lib directory
if [ -d "/usr/lib/insync" ]; then
    info "Temporarily hiding /usr/lib/insync during the build (requires sudo)..."
    sudo mv /usr/lib/insync /tmp/insync-build-temp
fi

# The Moonshine ONNX backend is always compiled in so both speech engines
# (whisper-cpp and Moonshine) are selectable in every AppImage. It links ONNX
# Runtime, fetched at build time, so this step needs network access.
if [ "$BUILD_MODE" = "vulkan" ]; then
    info "Compiling with Vulkan GPU support (whisper-cpp + Moonshine + Inflect + S1-mini sidecar)..."
    if [ "$CUDA_FOUND" = true ]; then
        warn "CUDA Toolkit was detected, but AppImages cannot bundle CUDA support"
        warn "because linuxdeploy attempts to bundle the massive CUDA libraries, which fails."
        warn "We are compiling with Vulkan GPU acceleration instead."
    fi
    info "Compiling voxctrl-llm-sidecar with Vulkan GPU acceleration..."
    cargo build --bin voxctrl-llm-sidecar --release --features vulkan
    info "Compiling voxctrl-cohere-sidecar (Cohere Transcribe) with Vulkan GPU acceleration..."
    cargo build --bin voxctrl-cohere-sidecar --release --features vulkan
    info "Compiling voxctrl-neutts-sidecar (NeuTTS, CPU only)..."
    cargo build --bin voxctrl-neutts-sidecar --release
    # Tauri's beforeBuildCommand rebuilds the sidecar; without this it would do
    # so without Vulkan and bundle that CPU-only copy over the one built above.
    export VOXCTRL_SIDECAR_FEATURES=vulkan
    TAURI_FEATURES="vulkan"
    if [ "$WEBGPU" = true ]; then
        info "Enabling WebGPU acceleration for Moonshine and Parakeet..."
        TAURI_FEATURES="vulkan,moonshine-webgpu,parakeet-webgpu"
        # linuxdeploy resolves the binary's libraries with ldd; point it at the
        # directory where ort leaves libwebgpu_dawn.so.
        export LD_LIBRARY_PATH="$ROOT_DIR/target/release${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    fi
    npx tauri build --verbose -- --features "$TAURI_FEATURES"
else
    info "Compiling for CPU only (whisper-cpp + Moonshine + Inflect)..."
    # Moonshine and Inflect-Micro are default features; only GPU backends and
    # `custom-protocol` need naming here.
    cargo build --bin voxctrl-llm-sidecar --release
    cargo build --bin voxctrl-cohere-sidecar --release
    cargo build --bin voxctrl-neutts-sidecar --release
    npx tauri build --verbose
fi

ok "Compilation finished successfully."

# ══════════════════════════════════════════════════════════════════════════════
# 4. Relocate & Expose Portable AppImage
# ══════════════════════════════════════════════════════════════════════════════
step "Exposing Portable AppImage to Root"

# Locate compiled AppImage files in target bundle directories
BUNDLE_DIR="./target/release/bundle/appimage"
if [ ! -d "$BUNDLE_DIR" ]; then
    # Fallback to local cargo/tauri target configurations
    BUNDLE_DIR="./src-tauri/target/release/bundle/appimage"
fi

FOUND_APPIMAGES=( $(find "$BUNDLE_DIR" -maxdepth 1 -name "*.AppImage" 2>/dev/null || true) )

if [ ${#FOUND_APPIMAGES[@]} -eq 0 ]; then
    fail "Could not locate compiled AppImage bundle in target outputs!"
    exit 1
fi

LATEST_BUNDLE="${FOUND_APPIMAGES[0]}"

# Slim the AppImage by stripping graphics, Wayland, and input libraries so it falls through
# to using the host system's native ones at runtime (resolves overlay UI and hotkey bugs).
info "Found compiled bundle: $LATEST_BUNDLE"
info "Slimming AppImage (stripping graphics, Wayland, and input libraries)..."

# Extract the AppImage
work=$(mktemp -d)
cp "$LATEST_BUNDLE" "$work/in.AppImage"
chmod +x "$work/in.AppImage"
( cd "$work" && ./in.AppImage --appimage-extract >/dev/null )

root="$work/squashfs-root"

# The WebGPU build links Dawn as a shared library. linuxdeploy bundles it when
# it can resolve it; make sure of it either way, in usr/lib where the binary's
# rpath ($ORIGIN/../lib, set in src-tauri/build.rs) and AppRun both look.
if [ "$WEBGPU" = true ]; then
    if [ -z "$(find "$root" -name 'libwebgpu_dawn.so*' -print -quit)" ]; then
        dawn="$(find "$ROOT_DIR/target/release" -maxdepth 1 -name 'libwebgpu_dawn.so' -print -quit)"
        if [ -z "$dawn" ]; then
            fail "WebGPU build requested but libwebgpu_dawn.so was not found in target/release"
            exit 1
        fi
        mkdir -p "$root/usr/lib"
        cp -L "$dawn" "$root/usr/lib/libwebgpu_dawn.so"
        info "Bundled libwebgpu_dawn.so into the AppImage"
    fi
fi

# Same for Microsoft's ONNX Runtime on hosts older than glibc 2.38 (above),
# with its licence.
if [ -n "$ORT_SHARED_LIB" ]; then
    if [ -z "$(find "$root" -name 'libonnxruntime.so.1' -print -quit)" ]; then
        mkdir -p "$root/usr/lib"
        cp -L "$ORT_SHARED_LIB" "$root/usr/lib/libonnxruntime.so.1"
        info "Bundled libonnxruntime.so.1 into the AppImage"
    fi
    mkdir -p "$root/usr/share/doc/voxctrl/onnxruntime"
    cp "$ROOT_DIR"/packaging/third-party-licenses/onnxruntime/* "$root/usr/share/doc/voxctrl/onnxruntime/"
fi

# Bundle WebKitGTK 4.1 helper processes (WebKitNetworkProcess, WebKitWebProcess)
helper_dir=""
for dir in "/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1" "/usr/lib/webkit2gtk-4.1" "/usr/lib64/webkit2gtk-4.1"; do
    if [ -d "$dir" ]; then
        helper_dir="$dir"
        break
    fi
done

# The bundled libwebkit2gtk has its helper-process directory compiled in as
# /usr/lib/x86_64-linux-gnu/webkit2gtk-4.1, which the Tauri bundler rewrites to
# ././/lib/x86_64-linux-gnu/webkit2gtk-4.1 — a path relative to the working
# directory, which linuxdeploy's AppRun sets to $APPDIR/usr. Release builds of
# WebKitGTK honour no environment override for it (WEBKIT_EXEC_PATH exists only
# in developer-mode builds), so the helpers must sit at exactly that relative
# path. WEBKIT_INJECTED_BUNDLE_PATH is honoured, but as a single directory, not
# a colon-separated search path.
if [ -n "$helper_dir" ]; then
    info "Found WebKitGTK helper processes in $helper_dir, bundling into AppImage..."
    mkdir -p "$root/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1"
    cp -r "$helper_dir"/* "$root/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/"
fi

for script in "$root/AppRun" "$root/apprun-hooks/linuxdeploy-plugin-gtk.sh"; do
    [ -f "$script" ] || continue
    sed -i '/^export WEBKIT_EXEC_PATH=/d; /^export WEBKIT_INJECTED_BUNDLE_PATH=/d' "$script"
    sed -i '2i export WEBKIT_EXEC_PATH="${APPDIR}/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1"' "$script"
    sed -i '3i export WEBKIT_INJECTED_BUNDLE_PATH="${APPDIR}/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/injected-bundle"' "$script"
done

# Some libraries can be neither stripped nor left on the library path, so they
# are parked in usr/lib/fallback instead: the AppRun hook exposes each one only
# when the host has no library of that soname, so a host with its own copy
# always wins.
#
#   libsystemd / libudev — the host's own libmount (Arch) links libsystemd and
#     needs a newer LIBSYSTEMD_* version node than the build host's copy, while
#     non-systemd distributions may not ship them at all and the bundled
#     WebKitGTK needs them.
#   libgstgl-1.0 / libwayland-server — the bundled WebKitGTK links both
#     directly, and the strip patterns below would delete them.
#     libgstgl-1.0.so.0 ships in libgstreamer-gl1.0-0, which
#     gstreamer1.0-plugins-base does not depend on, so a desktop with no
#     WebKit of its own can be missing it entirely and the app then dies with
#     "error while loading shared libraries: libgstgl-1.0.so.0".
#
# This has to run before the strip loop below, which skips usr/lib/fallback.
# Keep this list in sync with .github/workflows/release.yml.
#   libsharpyuv / libwebp* — Ubuntu 24.04 ships libsharpyuv as its own library
#     (22.04 had it inside libwebp). Bundled, it shadows the host's newer copy,
#     and a host libavif that needs SharpYuvConvertWithOptions then aborts the
#     whole app at launch: "symbol lookup error: /usr/lib/libavif.so.16:
#     undefined symbol: SharpYuvConvertWithOptions" (Arch, v0.8.0). Host-first,
#     because the bundled WebKitGTK still needs libwebp when the host has none.
#   libwebkit2gtk / libjavascriptcoregtk — the ubuntu-22.04 build host's
#     WebKitGTK renders a transparent window's compositing layers without
#     their alpha channel, so an overlay animating as it closes leaves an
#     opaque, blurry copy of its last frame on screen until the window is
#     destroyed (confirmed by running a released AppImage with its bundled
#     WebKit removed: the smear goes away). Newer WebKitGTK is fine, which is
#     why a local build of this script — bundling this machine's own, newer
#     WebKitGTK — never reproduced it. Host-first rather than stripped so a
#     desktop without WebKitGTK of its own still has a working app, which is
#     also why the helper processes bundled above stay where they are: they
#     are only ever used when this bundled copy is.
#   WebKitGTK's own dependencies — once the host's WebKitGTK wins (above),
#     every library it links must come from the host too, or a stale bundled
#     copy shadows the host's and the host WebKitGTK aborts: "symbol lookup
#     error: /usr/lib/libwebkit2gtk-4.1.so.0: undefined symbol:
#     manette_device_get_mapping" (Arch, v0.9.20). So the libraries only
#     WebKitGTK needs (libmanette, libsoup, libsecret, enchant, hyphen,
#     seccomp, xslt, lcms2, harfbuzz-icu, libatomic, woff2, and avif and jxl,
#     which newer WebKitGTK builds link) and what they in turn
#     pull in (gudev, evdev, psl, nghttp2, brotli, sqlite, gcrypt) are
#     host-first as well, still bundled for a desktop with no WebKitGTK.
#     check-appimage-webkit-deps.sh, run after the strip loop, fails the
#     build if a new one appears.
mkdir -p "$root/usr/lib/fallback"
for pat in 'libsystemd.so*' 'libudev.so*' \
           'libgstgl-1.0.so*' 'libwayland-server.so*' \
           'libwebkit2gtk-4.*.so*' 'libjavascriptcoregtk-4.*.so*' \
           'libsharpyuv.so*' 'libwebp.so*' 'libwebpdemux.so*' 'libwebpmux.so*' \
           `# WebKitGTK-only dependencies, and theirs (see above)` \
           'libmanette-0.2.so*' 'libgudev-1.0.so*' 'libevdev.so*' \
           'libsoup-3.0.so*' 'libpsl.so*' 'libnghttp2.so*' \
           'libbrotlidec.so*' 'libbrotlicommon.so*' 'libsqlite3.so*' \
           'libsecret-1.so*' 'libgcrypt.so*' 'libenchant-2.so*' \
           'libhyphen.so*' 'libseccomp.so*' 'libxslt.so*' \
           'liblcms2.so*' 'libharfbuzz-icu.so*' 'libatomic.so*' \
           'libwoff2dec.so*' 'libwoff2common.so*' \
           'libavif.so*' 'libjxl.so*' 'libjxl_threads.so*' 'libjxl_cms.so*' 'libhwy.so*' \
           'librice-io.so*' 'librice-proto.so*'; do
    find "$root" -name "$pat" -not -path '*/fallback/*' -print \
        -exec mv -t "$root/usr/lib/fallback/" {} + 2>/dev/null || true
done
info "Host-first fallback libraries: $(ls "$root/usr/lib/fallback" | tr '\n' ' ')"

# Strip graphics, Wayland, input libraries, and host-dependent/security libraries
# so the AppImage falls through to the host system's native versions at runtime.
# The rule: once a library comes from the host, every library it links against
# must come from the host too, or the host's copy resolves its symbols against
# our stale bundled one and aborts at startup (seen in the wild: GStreamer
# needing g_once_init_leave_pointer from GLib 2.80; GLib needing MOUNT_2_40 from
# libmount; GIO's TLS module needing GNUTLS_3_8_x). Only strip libraries whose
# soname is stable across distros — libxml2 (.so.2 vs .so.16 on Arch) and
# libunistring (.so.2 vs .so.5) are deliberately kept bundled for that reason.
# Keep this list in sync with .github/workflows/release.yml.
for pat in \
    'libwayland-*.so*' 'libEGL.so*' 'libGL.so*' 'libGLX.so*' \
    'libGLdispatch.so*' 'libOpenGL.so*' 'libglapi.so*' \
    'libgbm.so*' 'libdrm.so*' \
    'libxkbcommon.so*' 'libxkbcommon-x11.so*' \
    `# GLib family, and what the host's GLib/GIO link against` \
    'libglib-2.0.so*' 'libgobject-2.0.so*' 'libgio-2.0.so*' \
    'libgmodule-2.0.so*' 'libgthread-2.0.so*' \
    'libpcre2-8.so*' 'libpcre.so*' 'libffi.so*' \
    'libmount.so*' 'libblkid.so*' 'libselinux.so*' \
    `# GIO loads the host's TLS module, which needs the host's gnutls stack` \
    'libgiognutls.so' 'libgnutls.so*' 'libhogweed.so*' 'libnettle.so*' \
    'libtasn1.so*' 'libp11-kit.so*' 'libidn2.so*' \
    `# GStreamer, and what the host's GStreamer links against` \
    'libgstreamer-*.so*' 'libgst*.so*' 'liborc-0.4.so*' \
    'libunwind.so*' 'libdw.so*' 'libelf.so*' \
    'libbz2.so*' 'liblzma.so*' 'libzstd.so*' \
    'libvulkan.so*' 'libssl.so*' 'libcrypto.so*' \
    'libcanberra-gtk3.so*' 'libcanberra.so*' \
    'libcanberra-gtk-module.so' 'libcanberra-gtk3-module.so' \
    'libcolorreload-gtk-module.so' 'libwindow-decorations-gtk-module.so'; do
    find "$root" -name "$pat" -not -path '*/fallback/*' -print -delete 2>/dev/null || true
done

"$ROOT_DIR/scripts/check-appimage-webkit-deps.sh" "$root"

# Install the AppRun hook that exposes usr/lib/fallback host-first.
cp "$ROOT_DIR/scripts/appimage-hooks/host-first-fallback.sh" "$root/apprun-hooks/"
chmod +x "$root/apprun-hooks/host-first-fallback.sh"
if ! grep -q "host-first-fallback.sh" "$root/AppRun"; then
    sed -i '/^exec /i source "$this_dir"/apprun-hooks/host-first-fallback.sh' "$root/AppRun"
fi

# An audiocpp_server of the user's own (--audiocpp-server), in usr/lib/voxctrl
# where crates/voxctrl-tts/src/audiocpp.rs looks for a bundled one. It wins
# over the runtime VoxCtrl would otherwise download; the "audio.cpp server"
# setting still wins over it.
if [ -n "$BUNDLE_AUDIOCPP_SERVER" ]; then
    mkdir -p "$root/usr/lib/voxctrl"
    install -m 755 "$BUNDLE_AUDIOCPP_SERVER" "$root/usr/lib/voxctrl/audiocpp_server"
    info "Bundled audiocpp_server from $BUNDLE_AUDIOCPP_SERVER"
fi

# Repackage the AppImage. appimage-pack.sh embeds a runtime that also works on
# hosts without libfuse2 (Ubuntu 22.04 / Linux Mint 21 and newer ship fuse3
# only), falling back to appimagetool's own runtime if it cannot fetch one.
"$ROOT_DIR/scripts/appimage-pack.sh" "$root" "$LATEST_BUNDLE" "$ROOT_DIR/appimagetool.bin" >/dev/null

rm -rf "$work"
ok "AppImage successfully slimmed."

if [ "$BUILD_MODE" = "vulkan" ] && [ "$WEBGPU" = true ]; then
    # The updater reads "vulkan" and "webgpu" off the file name to keep a user
    # on the variant they installed (crates/voxctrl-update/src/install.rs).
    PORTABLE_PATH="./${APP_NAME}-linux-x86_64-vulkan-webgpu.AppImage"
elif [ "$BUILD_MODE" = "vulkan" ]; then
    PORTABLE_PATH="./${APP_NAME}-linux-x86_64-vulkan.AppImage"
else
    PORTABLE_PATH="./${APP_NAME}-linux-x86_64.AppImage"
fi
SYMLINK_PATH="./${APP_NAME}-latest-x86_64.AppImage"

info "Moving and exposing portable AppImage to root..."
rm -f "$PORTABLE_PATH"
cp "$LATEST_BUNDLE" "$PORTABLE_PATH"
chmod +x "$PORTABLE_PATH"

# Establish a latest symlink to maintain compatibility for local scripts/runners
ln -sf "$(basename "$PORTABLE_PATH")" "$SYMLINK_PATH"
info "Created latest symlink: $SYMLINK_PATH -> $PORTABLE_PATH"

echo ""
echo -e "${BOLD}==================================================${NC}"
echo -e "${BOLD}  Portable AppImage Compiled Successfully!${NC}"
echo -e "${BOLD}==================================================${NC}"
echo ""
echo "  Your fully standalone, portable application is ready:"
echo -e "    👉 ${GREEN}${PORTABLE_PATH}${NC} ($(du -sh "$PORTABLE_PATH" | cut -f1))"
echo -e "    👉 Symlink: ${GREEN}${SYMLINK_PATH}${NC}"
echo ""
echo "  To launch and test the application directly, run:"
echo "    $PORTABLE_PATH"
echo ""
