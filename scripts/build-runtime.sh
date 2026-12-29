#!/usr/bin/env bash
# Builds libmpv-2.dll of mpv 0.42.0 and ffmpeg.exe 9.1 into dist/. Runs in the container that .github/workflows/runtime.yml names.
# The ready-made downloads don't fit. mpv's contains libzvbi, parts of which are under GPL version 2 only and must not be combined with the version 3 code around it; the image has been without it since 2026-11-07. Those of mpv and FFmpeg-Builds both contain libdvdcss, which decrypts copy-protected DVDs. Distributing that is not allowed everywhere.
# fetch-sources.sh collects the source of exactly this build, so change the revisions in both files together.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist
dist="$PWD/dist"
own_patch="$PWD/scripts/mpv-rife.patch"
work=$(mktemp -d)
# meson tries out test programs with Wine, which does not accept GitHub's home folder.
export WINEPREFIX="$work/wine"
# FFmpeg's own fix for the newer Vulkan headers in the image.
vulkan_fix=8538c65284488a4d6fb16e1a2f1624269b98e7bc

# Puts one commit into a new folder, plus the change of one later commit if there is a fourth argument.
checkout() {
    local folder=$1 url=$2 commit=$3 fix=${4:-}
    git init -q "$folder"
    git -C "$folder" fetch -q --depth=1 "$url" "$commit"
    git -C "$folder" checkout -q FETCH_HEAD
    if [[ -n $fix ]]; then
        git -C "$folder" fetch -q --depth=2 "$url" "$fix"
        git -C "$folder" diff FETCH_HEAD^ FETCH_HEAD | git -C "$folder" apply --index
        git -C "$folder" -c user.name=Karfunkel -c user.email=karfunkel@localhost commit -q -m "Apply $fix"
    fi
}

# Replaces the image's libdvdread by one without libdvdcss, built with the same recipe. DVDs without copy protection still play.
checkout "$work/recipes" https://github.com/FFmpeg-Builds/FFmpeg-Builds.git a6222845551dbde93de4ada2df6b9e3b0057830a
recipe="$work/recipes/scripts.d/50-dvd/40-libdvdread.sh"
sed -i 's/-Dlibdvdcss=enabled/-Dlibdvdcss=disabled/' "$recipe"
rm -r "${FFBUILD_PREFIX:?}"/{include/dvdcss,lib/libdvdcss.a,lib/pkgconfig/libdvdcss.pc}
(
    source "$recipe"
    checkout "$work/libdvdread" "$SCRIPT_REPO" "$SCRIPT_COMMIT"
    cd "$work/libdvdread"
    FFBUILD_DESTDIR=/
    ffbuild_dockerbuild
)

# ffmpeg.exe, configured like in FFmpeg-Builds' build.sh.
checkout "$work/ffmpeg" https://github.com/FFmpeg/FFmpeg.git b19b76de5528db185d0887a931957afbb16d3194 "$vulkan_fix"
cd "$work/ffmpeg"
./configure --pkg-config-flags=--static $FFBUILD_TARGET_FLAGS $FF_CONFIGURE \
    --extra-cflags="$FF_CFLAGS" --extra-cxxflags="$FF_CXXFLAGS" --extra-libs="$FF_LIBS" --extra-ldflags="$FF_LDFLAGS" --extra-ldexeflags="$FF_LDEXEFLAGS" \
    --cc="$CC" --cxx="$CXX" --ar="$AR" --ranlib="$RANLIB" --nm="$NM" \
    --extra-version=9.1 --disable-ffplay --disable-ffprobe --disable-doc || { cat ffbuild/config.log; exit 1; }
make -j"$(nproc)"
cp ffmpeg.exe "$dist"
cp COPYING.GPLv3 "$dist/LICENSE"

# libmpv-2.dll. mpv's script clones whatever is newest, so this points it at copies that stand at the given commits.
pin() {
    local url=$1 commit=$2 branch=${3:-main} fix=${4:-} copy="$work/pins/$(basename "$1" .git)"
    checkout "$copy" "$url" "$commit" "$fix"
    git -C "$copy" checkout -q -B "$branch"
    git config --global "url.file://$copy.insteadOf" "$url"
}
pin https://github.com/FFmpeg/FFmpeg.git baa68e68b34e2de912eb7e94342cebd2545f05ed main "$vulkan_fix"
pin https://github.com/LuaJIT/LuaJIT.git ea9eb7edb5eac4a9d175d74523db34fac0fa5180 v2.1
pin https://github.com/saitoha/libsixel.git f0b705a365563c56f977afaca73997ca68669c62
pin https://github.com/libarchive/libarchive.git 2774b74cb7269c9b5fa89e7d876b11d5a729c421
pin https://github.com/afishhh/subrandr.git a41311bb5e382abcc47ef141e2ea1098d22a8d58

git clone -q --depth=1 -b v0.42.0 https://github.com/mpv-player/mpv.git "$work/mpv"
cd "$work/mpv"
[[ $(git rev-parse HEAD) == b0841e8c4d156b8403dc1876c4cbd9011eb583f3 ]]
# The filter that makes new frames with rife.dll, and what we change about it: it never computes on the processor or through Direct3D, takes a new network after a failure, and leaves slides alone.
checkout "$work/rife" https://github.com/playeriv65/rife.cpp.git bf43d9e4a77968c826b776215ceccae1b597eb72
git apply "$work"/rife/players/mpv/patches/000[12]-*.patch
git apply "$own_patch"
cp "$work/rife/include/rife.h" video/filter/
sed -i 's/{win32-smtc,zimg}=enabled/{win32-smtc,zimg,rife}=enabled/' ci/build-mingw64-full.sh
./ci/build-mingw64-full.sh
grep -q 'New frames in between (RIFE)' artifact-libmpv/libmpv-2.dll
grep -q 'mujs-1.3.8' subprojects/mujs.wrap || { echo 'mpv took another version of mujs than fetch-sources.sh'; exit 1; }
cp artifact-libmpv/libmpv-2.dll "$dist"

# FFmpeg lists its configure flags in both files. libdvdcss reads these environment variables.
cd "$dist"
for file in libmpv-2.dll ffmpeg.exe; do
    grep -q -- --disable-libzvbi "$file" || { echo "libzvbi is in $file"; exit 1; }
    if grep -qE 'DVDCSS_(METHOD|VERBOSE|CACHE)' "$file"; then echo "libdvdcss is in $file"; exit 1; fi
done
sha256sum ./*
