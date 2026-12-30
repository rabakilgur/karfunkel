#!/usr/bin/env bash
# Collects the source of everything inside libmpv-2.dll, ffmpeg.exe and speech.exe in dist/third-party-sources.tar. Their licences ask for it to be offered along with them.
# Runs on Ubuntu with autoconf, automake, autopoint, cargo, gettext, libtool, meson, python3 and subversion.
# The revisions belong to the binaries that build-runtime.sh builds and fetch-runtime.ps1 pins. Change them together, then copy library-licenses.txt from the result to assets/.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export work out="$work/third-party-sources"
mkdir -p "$out/libraries" "$work/bin" "$work/licenses" "$work/logs"
declare -A queued

# Runs the download commands of one component and packs the result without its version history.
fetch() {
    set -euo pipefail
    shopt -s dotglob
    local name=$1 commands=$2 folder
    folder=$(mktemp -d)
    cd "$folder"
    eval "$commands"
    cd "$folder"
    if [[ -f Cargo.lock && ! -f .cargo/config.toml ]]; then cargo vendor --locked --versioned-dirs > /dev/null; fi
    mkdir "$work/licenses/$name"
    find . -maxdepth 4 -type f -regextype posix-extended -iregex '.*/(licen[cs]e|copying|copyright|notice|patents|unlicense)[^/]*(/[^/]*)?' \
        -not -path '*/.git/*' -not -iregex '.*\.(am|c|cc|cpp|h|hpp|html|in|js|json|py|rs|sh|toml|yml)' -exec cp --parents -t "$work/licenses/$name" {} +
    tar --exclude=.git --exclude=.svn -I xz -cpf "$out/libraries/$name.tar.xz" .
    rm -rf "$folder"
}
export -f fetch

# Queues a component, unless the other binary contains the same one. FFmpeg-Builds gives its downloads the same names.
add() {
    local binary=$1 component=$2 origin=$3 commands=$4 name
    name="${component}_$(sha256sum <<< "$commands" | cut -d' ' -f1)"
    printf '%s\t%s\n' "$name.tar.xz" "$origin" >> "$out/$binary.txt"
    [[ -n ${queued[$name]:-} ]] || printf '%s\0%s\0' "$name" "$commands" >> "$work/queue"
    queued[$name]=1
}

add_git() {
    add "$1" "$2" "$3 $4" "git-mini-clone \"$3\" \"$4\" ."
}

# FFmpeg at the given commit, with its own later fix for newer Vulkan headers.
add_ffmpeg() {
    local url=https://github.com/FFmpeg/FFmpeg.git fix=8538c65284488a4d6fb16e1a2f1624269b98e7bc
    add "$1" ffmpeg "$url $2 with the change of $fix" "git-mini-clone $url $2 . && git fetch --depth=2 origin $fix && git diff FETCH_HEAD^ FETCH_HEAD | git apply"
}

# Queues every library in the image that FFmpeg-Builds made from this commit for its variant win64-gpl. build-runtime.sh takes libdvdcss out. A second argument takes only those with this in their path.
add_image() {
    local binary=$1 part=${2:-} commit=a6222845551dbde93de4ada2df6b9e3b0057830a recipe="$work/recipe-$1" script commands
    git init -q "$recipe"
    git -C "$recipe" fetch -q --depth=1 https://github.com/FFmpeg-Builds/FFmpeg-Builds.git "$commit"
    git -C "$recipe" checkout -q FETCH_HEAD
    for script in "$recipe"/images/base/*.sh; do install "$script" "$work/bin/$(basename "$script" .sh)"; done
    add_git "$binary" FFmpeg-Builds https://github.com/FFmpeg-Builds/FFmpeg-Builds.git "$commit"
    for script in "$recipe"/scripts.d/*.sh "$recipe"/scripts.d/*/*.sh; do
        [[ $script == *"$part"* && $script != */30-libdvdcss.sh ]] || continue
        commands=$(
            set +u
            cd "$recipe"
            source util/vars.sh win64 gpl
            source util/dl_functions.sh
            source "$script"
            if ffbuild_enabled; then ffbuild_dockerdl; fi
        )
        [[ -z $commands ]] || add "$binary" "$(basename "$script" .sh)" "$(sed -n 's/^SCRIPT_[A-Z0-9]*="\(.*\)"$/\1/p' "$script" | paste -sd ' ')" "$commands"
    done
}

add_image libmpv
add libmpv mpv 'https://github.com/mpv-player/mpv.git b0841e8c4d156b8403dc1876c4cbd9011eb583f3 with karfunkel/*.patch' \
    "git-mini-clone https://github.com/mpv-player/mpv.git b0841e8c4d156b8403dc1876c4cbd9011eb583f3 . && git clone -q https://github.com/playeriv65/rife.cpp.git /tmp/rife && git -C /tmp/rife checkout -q bf43d9e4a77968c826b776215ceccae1b597eb72 && mkdir karfunkel && cp /tmp/rife/players/mpv/patches/000[12]-*.patch '$PWD/scripts/mpv-rife.patch' karfunkel && git apply karfunkel/000*.patch && git apply karfunkel/mpv-rife.patch && cp /tmp/rife/include/rife.h video/filter/"
add_git libmpv rife.cpp https://github.com/playeriv65/rife.cpp.git bf43d9e4a77968c826b776215ceccae1b597eb72
add_ffmpeg libmpv baa68e68b34e2de912eb7e94342cebd2545f05ed
add_git libmpv luajit https://github.com/LuaJIT/LuaJIT.git ea9eb7edb5eac4a9d175d74523db34fac0fa5180
add_git libmpv libsixel https://github.com/saitoha/libsixel.git f0b705a365563c56f977afaca73997ca68669c62
add_git libmpv libarchive https://github.com/libarchive/libarchive.git 2774b74cb7269c9b5fa89e7d876b11d5a729c421
add_git libmpv subrandr https://github.com/afishhh/subrandr.git a41311bb5e382abcc47ef141e2ea1098d22a8d58
add_git libmpv uchardet https://gitlab.freedesktop.org/uchardet/uchardet.git ae6302a016088ad07177f86d417b20010053632b
add_git libmpv cppwinrt https://github.com/microsoft/cppwinrt.git 69c78cfc7920367c4ce9cc024cf8c5b8d217fb1b
add_git libmpv winmd https://github.com/microsoft/winmd.git 0f1eae3bfa63fa2ba3c2912cbfe72a01db94cc5a
add libmpv windows-rs 'https://github.com/microsoft/windows-rs.git 73 (only crates/libs/bindgen/default)' \
    'git clone --depth=1 --filter=blob:none --sparse -b 73 https://github.com/microsoft/windows-rs.git . && git sparse-checkout set crates/libs/bindgen/default'
add libmpv mujs 'https://github.com/ArtifexSoftware/mujs.git 1.3.8, https://wrapdb.mesonbuild.com/v2/mujs_1.3.8-1/get_patch' \
    'git-mini-clone https://github.com/ArtifexSoftware/mujs.git 1.3.8 . && curl -fsSL https://wrapdb.mesonbuild.com/v2/mujs_1.3.8-1/get_patch -o mujs_1.3.8-1_patch.zip'

add_image ffmpeg
add_ffmpeg ffmpeg b19b76de5528db185d0887a931957afbb16d3194

add_git speech whisper.cpp https://github.com/ggml-org/whisper.cpp.git 96ec4d9823e9d0211944172da35f9f29134af990
add_image speech vulkan
add speech silero-vad 'https://huggingface.co/ggml-org/whisper-vad 9ffd54a1e1ee413ddf265af9913beaf518d1639b, made from https://github.com/snakers4/silero-vad v6.2' \
    'curl -fsSLO https://raw.githubusercontent.com/snakers4/silero-vad/v6.2/LICENSE && curl -fsSL https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin -o ggml-silero-v6.2.0.bin'

export PATH="$work/bin:$PATH"
xargs -0 -n2 -P8 bash -c 'fetch "$@" > "$work/logs/$1" 2>&1 || { tail -n 30 "$work/logs/$1"; echo "Could not fetch $1"; exit 1; }' _ < "$work/queue"

# Every licence text once, after the places it was found in.
python3 - "$work/licenses" "$out/library-licenses.txt" << 'PYTHON'
import pathlib, sys

root = pathlib.Path(sys.argv[1])
places = {}
without = []
for component in sorted(root.iterdir()):
    files = sorted(path for path in component.rglob("*") if path.is_file())
    if not files:
        without.append(component.name.rsplit("_", 1)[0])
    for path in files:
        text = path.read_bytes().decode("utf-8", "replace").replace("\r\n", "\n").strip()
        name = component.name.rsplit("_", 1)[0] + "/" + path.relative_to(component).as_posix()
        places.setdefault(text, set()).add(name)
with open(sys.argv[2], "w", encoding="utf-8", newline="\n") as result:
    result.write("Licence texts of the libraries inside libmpv-2.dll, ffmpeg.exe and speech.exe and of rife.dll, each after the places in their source where it was found.\n")
    result.write("These have no licence file, their terms are at the top of their source files: " + ", ".join(sorted(set(without))) + "\n")
    for text, names in places.items():
        result.write("\n" + "=" * 80 + "\n" + "\n".join(sorted(names)) + "\n" + "-" * 80 + "\n" + text + "\n")
PYTHON

cat > "$out/README.txt" << 'TEXT'
Source code of the programs that Karfunkel ships next to its own, libmpv-2.dll with rife.dll, which it loads, ffmpeg.exe and speech.exe, with all libraries inside them.

libmpv.txt, ffmpeg.txt and speech.txt list what is inside libmpv-2.dll, ffmpeg.exe and speech.exe: the archive in libraries/, then where it comes from and its revision. The archives leave out the version history.

libmpv-2.dll and ffmpeg.exe were built by scripts/build-runtime.sh, speech.exe by scripts/build-speech.sh from scripts/speech.cpp, and rife.dll by scripts/build-rife.ps1, all run by .github/workflows/runtime.yml in https://github.com/rabakilgur/karfunkel, inside the image that FFmpeg-Builds makes for its variant "win64 gpl". The archive of FFmpeg-Builds holds the build steps and patches of the libraries in that image; to build it with these archives instead of downloading, put them into its folder .cache/downloads. Its libdvdcss is not here because the programs were built without it.

library-licenses.txt holds the licence texts.
TEXT

mkdir -p dist
tar -cf dist/third-party-sources.tar -C "$work" third-party-sources
wc -l "$out"/*.txt
du -h dist/third-party-sources.tar
