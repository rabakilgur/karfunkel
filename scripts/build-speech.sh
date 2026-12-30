#!/usr/bin/env bash
# Builds speech.exe, which turns speech into text with whisper.cpp, into dist/. Runs in the container that .github/workflows/runtime.yml names, which has the libraries for Vulkan.
# fetch-sources.sh collects the source of exactly this build, so change the revisions in both files together.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist
dist="$PWD/dist"
source="$PWD/scripts/speech.cpp"
work=$(mktemp -d)

# v1.9.6
git init -q "$work/whisper"
git -C "$work/whisper" fetch -q --depth=1 https://github.com/ggml-org/whisper.cpp.git 96ec4d9823e9d0211944172da35f9f29134af990
git -C "$work/whisper" checkout -q FETCH_HEAD
# Ubuntu's glslc knows this number format but not all of what the shaders do with it. No model of ours uses it.
perl -0pi -e 's/test_shader_extension_support\(\s*"GL_EXT_bfloat16"[^)]*\)// or die' "$work/whisper/ggml/src/ggml-vulkan/CMakeLists.txt"

# It compiles the shaders and is not part of the result.
command -v glslc || { apt-get update -q && apt-get install -qy --no-install-recommends glslc; }

# Every processor that Windows 11 runs on and that is quick enough for this has AVX2. The program checks nothing, so the app has to.
cmake -GNinja -S "$work/whisper" -B "$work/build" -DCMAKE_TOOLCHAIN_FILE="$FFBUILD_CMAKE_TOOLCHAIN" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$work/out" \
    -DBUILD_SHARED_LIBS=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_EXAMPLES=OFF -DWHISPER_BUILD_SERVER=OFF \
    -DGGML_CCACHE=OFF -DGGML_OPENMP=OFF -DGGML_VULKAN=ON -DVulkan_GLSLC_EXECUTABLE="$(command -v glslc)" \
    -DGGML_NATIVE=OFF -DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_F16C=ON -DGGML_AVX2=ON -DGGML_BMI2=ON -DGGML_FMA=ON
ninja -C "$work/build" install

cd "$work"
# Silero VAD 6.2.0, the network that finds speech.
curl -fsSL https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin -o vad_model
sha256sum -c <<< '2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987  vad_model'
{ echo 'extern const unsigned char vad_model[]; extern const unsigned int vad_model_len;'; xxd -i vad_model | sed 's/^unsigned/const unsigned/'; } > vad_model.cpp
libraries=(out/lib/*.a)
$CXX $CXXFLAGS -std=c++17 -Wall -Wextra -I out/include "$source" vad_model.cpp -o speech.exe -static -s \
    -Wl,--start-group "${libraries[@]}" $(pkg-config --static --libs vulkan) -Wl,--end-group
cp speech.exe "$dist"
ls -l "$dist"
