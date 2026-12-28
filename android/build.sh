#!/usr/bin/env bash
set -euo pipefail

# Build Hushroom Android APK (arm64-v8a).
# Usage: ./android/build.sh [--no-voice] [--release]

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ANDROID_DIR="$ROOT/android"
CRATE_DIR="$ROOT/crates/hushroom-android"

VOICE=1
PROFILE="debug"
CARGO_FLAGS=()
GRADLE_TASK=":app:assembleDebug"

for arg in "$@"; do
  case "$arg" in
    --no-voice) VOICE=0 ;;
    --voice) VOICE=1 ;;
    --release)
      PROFILE="release"
      CARGO_FLAGS+=(--release)
      GRADLE_TASK=":app:assembleRelease"
      ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: $0 [--voice|--no-voice] [--release]" >&2
      exit 1
      ;;
  esac
done

if [ "$VOICE" -eq 1 ]; then
  CARGO_FLAGS+=(--features voice)
fi

# Locate Android NDK
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  if [ -d "/opt/homebrew/share/android-ndk" ]; then
    export ANDROID_NDK_HOME="/opt/homebrew/share/android-ndk"
  elif [ -d "${ANDROID_HOME:-$HOME/Library/Android/sdk}/ndk" ]; then
    export ANDROID_NDK_HOME="$(ls -d "${ANDROID_HOME:-$HOME/Library/Android/sdk}"/ndk/* | sort -V | tail -1)"
  else
    echo "ANDROID_NDK_HOME not set and NDK not found." >&2
    exit 1
  fi
fi

# Locate Android SDK
if [ -z "${ANDROID_HOME:-}" ] || [ ! -d "${ANDROID_HOME:-}" ]; then
  if [ -d "/opt/homebrew/share/android-commandlinetools" ]; then
    export ANDROID_HOME="/opt/homebrew/share/android-commandlinetools"
  elif [ -d "$HOME/Library/Android/sdk" ]; then
    export ANDROID_HOME="$HOME/Library/Android/sdk"
  else
    echo "ANDROID_HOME not set and Android SDK not found." >&2
    exit 1
  fi
fi
export ANDROID_SDK_ROOT="$ANDROID_HOME"

# Locate JDK 17/21
if [ -z "${JAVA_HOME:-}" ]; then
  if [ -d "/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home" ]; then
    export JAVA_HOME="/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home"
  elif [ -d "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home" ]; then
    export JAVA_HOME="/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"
  fi
fi

NDK_BIN="$(echo "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin | awk '{print $1}')"
CC_BIN="$NDK_BIN/aarch64-linux-android26-clang"
CXX_BIN="$NDK_BIN/aarch64-linux-android26-clang++"
AR_BIN="$NDK_BIN/llvm-ar"

echo "==> Building libhushroom_android.so (arm64-v8a, profile=$PROFILE, voice=$VOICE)"
CC_aarch64_linux_android="$CC_BIN" \
CXX_aarch64_linux_android="$CXX_BIN" \
AR_aarch64_linux_android="$AR_BIN" \
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_BIN" \
cargo build \
  --locked \
  --manifest-path "$CRATE_DIR/Cargo.toml" \
  --target aarch64-linux-android \
  ${CARGO_FLAGS[@]+"${CARGO_FLAGS[@]}"}

SO_PATH="$CRATE_DIR/target/aarch64-linux-android/$PROFILE/libhushroom_android.so"
JNILIBS_DIR="$ANDROID_DIR/app/src/main/jniLibs/arm64-v8a"
mkdir -p "$JNILIBS_DIR"
cp "$SO_PATH" "$JNILIBS_DIR/libhushroom_android.so"

# Stage libwebrtc.jar when voice is enabled; clean it otherwise.
LIBS_DIR="$ANDROID_DIR/app/libs"
mkdir -p "$LIBS_DIR"
rm -f "$LIBS_DIR/libwebrtc.jar"
if [ "$VOICE" -eq 1 ]; then
  WEBRTC_JAR="$(find "$CRATE_DIR/target" -path '*android-arm64*libwebrtc.jar' -print -quit)"
  if [ -z "$WEBRTC_JAR" ]; then
    echo "Could not locate Android libwebrtc.jar in $CRATE_DIR/target" >&2
    exit 1
  fi
  cp "$WEBRTC_JAR" "$LIBS_DIR/libwebrtc.jar"
  echo "==> Staged libwebrtc.jar from $WEBRTC_JAR"
fi

# Resolve gpui-mobile's Cargo checkout src/ directory for its Android Java glue.
GPUI_MOBILE_MANIFEST="$(cargo metadata --manifest-path "$CRATE_DIR/Cargo.toml" --format-version 1 \
  | python3 -c 'import json,sys; m=json.load(sys.stdin); print(next(p["manifest_path"] for p in m["packages"] if p["name"]=="gpui-mobile"))')"
GPUI_MOBILE_SRC="$(dirname "$GPUI_MOBILE_MANIFEST")/src"
echo "==> Using gpui-mobile Java sources from $GPUI_MOBILE_SRC"

echo "==> Assembling APK via Gradle ($GRADLE_TASK)"
(cd "$ANDROID_DIR" && ./gradlew "$GRADLE_TASK" "-PgpuiMobileSrc=$GPUI_MOBILE_SRC")

APK_OUT="$(find "$ANDROID_DIR/app/build/outputs/apk/$PROFILE" -name '*.apk' -print | sort | tail -1)"
echo "==> Built APK: $APK_OUT ($(du -h "$APK_OUT" | awk '{print $1}'))"
