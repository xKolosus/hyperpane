#!/usr/bin/env bash
# Builds an example as Android apps (.apk) with the SDK's own tools, without Gradle.
#
#   ANDROID_HOME=... JAVA_HOME=... android/build.sh <aarch64|x86_64> <example> <app>:<name>:<colour> ...
#
# The example is a shared library (`crate-type = ["cdylib"]` in Cargo.toml), built once; each
# <app> becomes a package of its own, dev.hyperpane.<app>, with <name> under its icon
# (android/icons/<app>.xml, or app.xml, on <colour>, as 2F5BD3). `platform::package()` tells the library which one it runs in.
# The results are target/android/<app>-<arch>.apk, signed with a debug key made here the
# first time: for trying them on a phone (aarch64) or an emulator (x86_64), not for a store.
set -euo pipefail
arch=$1 example=$2
shift 2
cd "$(dirname "$0")/.."
newest() { ls -d "$1"/* | sort -V | tail -1; }
tools=$(newest "$ANDROID_HOME/build-tools")
platform=$(newest "$ANDROID_HOME/platforms")/android.jar
ndk=$(newest "$ANDROID_HOME/ndk")
clang=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*)/bin
case $arch in aarch64) abi=arm64-v8a ;; x86_64) abi=x86_64 ;; *) echo "unknown: $arch" >&2; exit 2 ;; esac
case $(uname -s) in MINGW* | MSYS*) cmd=.cmd bat=.bat exe=.exe ;; *) cmd='' bat='' exe='' ;; esac
target=$arch-linux-android
out=${CARGO_TARGET_DIR:-target}/android
work=$out/work-$example-$arch
rm -rf "$work" && mkdir -p "$work/classes" "$work/apk/lib/$abi"

# The library. Its pages are aligned for phones with 16 KB ones.
up=$(echo "$target" | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${up}_LINKER=$clang/${target}30-clang$cmd"
export "CARGO_TARGET_${up}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
"${CARGO:-cargo}" rustc --release --offline --locked --example "$example" --target "$target"
cp "${CARGO_TARGET_DIR:-target}/$target/release/examples/lib$example.so" "$work/apk/lib/$abi/"
"$clang/llvm-strip$exe" "$work/apk/lib/$abi/lib$example.so"

# The Java layer.
"$JAVA_HOME/bin/javac$exe" -Xlint:all -Werror --release 17 -cp "$platform" -d "$work/classes" android/java/dev/hyperpane/*.java
"$tools/d8$bat" --release --min-api 30 --lib "$platform" --output "$work/apk" "$work"/classes/dev/hyperpane/*.class

key=$out/debug.keystore
[ -f "$key" ] || "$JAVA_HOME/bin/keytool$exe" -genkeypair -keystore "$key" -storepass android -keypass android -alias debug -keyalg EC -validity 10000 -dname "CN=Hyperpane debug" 2> /dev/null

# Each app: its manifest and icon, the code, the library (stored, so it is mapped from the
# file), the signature.
for one in "$@"; do
    IFS=: read -r app name colour <<< "$one"
    mine=$work/$app
    mkdir -p "$mine/res/drawable" "$mine/res/mipmap-anydpi" "$mine/res/values"
    drawing=android/icons/$app.xml
    [ -f "$drawing" ] || drawing=android/icons/app.xml
    cp "$drawing" "$mine/res/drawable/icon_drawing.xml"
    echo "<resources><color name=\"icon\">#$colour</color></resources>" > "$mine/res/values/colour.xml"
    echo '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android"><background android:drawable="@color/icon" /><foreground android:drawable="@drawable/icon_drawing" /><monochrome android:drawable="@drawable/icon_drawing" /></adaptive-icon>' > "$mine/res/mipmap-anydpi/icon.xml"
    sed -e "s/\"PACKAGE\"/\"dev.hyperpane.$app\"/" -e "s/\"NAME\"/\"$name\"/" -e "s/\"LIBRARY\"/\"$example\"/" android/AndroidManifest.xml > "$mine/AndroidManifest.xml"
    "$tools/aapt2$exe" compile --dir "$mine/res" -o "$mine/res.zip"
    "$tools/aapt2$exe" link --debug-mode -o "$mine/bare.apk" -I "$platform" --manifest "$mine/AndroidManifest.xml" "$mine/res.zip"
    (cd "$work/apk" && "$JAVA_HOME/bin/jar$exe" --update --no-compress --no-manifest --file "../$app/bare.apk" classes.dex lib)
    "$tools/zipalign$exe" -P 16 -f 4 "$mine/bare.apk" "$mine/aligned.apk"
    "$tools/apksigner$bat" sign --ks "$key" --ks-pass pass:android --out "$out/$app-$arch.apk" "$mine/aligned.apk"
    "$tools/apksigner$bat" verify "$out/$app-$arch.apk"
    echo "$out/$app-$arch.apk"
done
