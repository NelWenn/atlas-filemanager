#!/usr/bin/env bash
# Builds AtlasSetup-<version>.exe, the one Windows installer for ARM64 and x64, from macOS or Linux.
#
#   scripts/build-windows-setup.sh 0.4.0
#
# Needs LLVM (clang-cl, lld-link, llvm-rc) in PATH, cargo-xwin, and the Rust targets
# aarch64-pc-windows-msvc and x86_64-pc-windows-msvc. Only Windows can compile its shaders: copy the
# .hlsl and .dxbc files of a build made there (target/release/build/gpui_ce_render-*/out) to
# target/dxbc; a build made of other shaders is refused. Result: target/setup/.
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?version, such as 0.4.0}
repo=https://github.com/NelWenn/atlas-filemanager
out=target/setup
programs=(atlas atlas-search-service atlas-cloud-extension atlas-icon-extension)

# Two build scripts expect Windows' own tools: `ring` calls clang with clang-cl's include switch,
# and .rc files name their files from the package's folder, where llvm-rc does not look.
shims=$PWD/$out/shims
mkdir -p "$shims"
cat > "$shims/clang" <<SHIM
#!/usr/bin/env bash
args=()
for arg in "\$@"; do
    [ "\$arg" = /imsvc ] && arg=-isystem
    args+=("\$arg")
done
exec "$(command -v clang-cl | xargs dirname)/clang" "\${args[@]}"
SHIM
cat > "$shims/llvm-rc" <<SHIM
#!/usr/bin/env bash
cd "\${CARGO_MANIFEST_DIR:-.}" && exec "$(command -v llvm-rc)" "\$@"
SHIM
chmod +x "$shims"/*
export PATH="$shims:$PATH"

export GPUI_RENDER_DXBC_DIR=$PWD/target/dxbc
export ATLAS_RELEASE_VERSION=$version
export ATLAS_RELEASES_URL=$repo/releases
export ATLAS_SOURCE_URL=$repo/tree/v$version
# With the C runtime inside the programs, nothing else has to be installed.
export RUSTFLAGS="-C target-feature=+crt-static"

# Panic messages and C assertions carry the source paths of this computer, and so the name of its
# user: the home folder becomes /build, padded with slashes so that nothing moves in the file.
forget_home() {
    perl -0777 -pi -e 'BEGIN {
            $home = shift;
            $new = substr("/build" . "/" x length $home, 0, length $home);
            ($home16, $new16) = map { join "\0", split // } $home, $new;
        }
        s/\Q$home\E/$new/g; s/\Q$home16\E/$new16/g' "$HOME" "$@"
}

for arch in arm64 x64; do
    target=aarch64-pc-windows-msvc
    packages=("${programs[@]/#/-p}")
    if [ $arch = x64 ]; then
        target=x86_64-pc-windows-msvc
        packages+=(-patlas-setup)
    fi
    cargo xwin build --release --locked --target $target --target-dir target/xwin "${packages[@]}"
    rm -rf "${out:?}/$arch"
    mkdir -p "$out/$arch"
    for program in "${programs[@]}"; do
        cp "target/xwin/$target/release/$program.exe" "$out/$arch/"
    done
    forget_home "$out/$arch"/*.exe
    cp LICENSE "$out/$arch/LICENSE.txt"
    cp NOTICE "$out/$arch/NOTICE.txt"
    cp legal/THIRD-PARTY-NOTICES.txt legal/resources/UnRAR-NOTICE.txt "$out/$arch/"
    cat > "$out/$arch/SOURCE-CODE.txt" <<TEXT
Atlas $version, source code and build instructions:
$ATLAS_SOURCE_URL
AGPL-3.0-or-later. Third-party components keep their own licenses.
TEXT
done

unset RUSTFLAGS
cp target/xwin/x86_64-pc-windows-msvc/release/atlas-setup.exe "$out/"
forget_home "$out/atlas-setup.exe"
cargo run --release --locked --quiet -p atlas-setup -- --pack "$out/atlas-setup.exe" \
    "$out/AtlasSetup-$version.exe" "$out/x64" "$out/arm64"
(cd "$out" && shasum -a 256 "AtlasSetup-$version.exe" | tee "AtlasSetup-$version.exe.sha256")
