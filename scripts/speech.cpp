// Turns speech into text with whisper.cpp, as a program of its own: a failing graphics driver must not take the player along.
// speech <model> <language or "auto"> <"transcribe" or "translate">
// It reads sound as 32-bit floats, mono, 16 kHz, and writes lines with tabs in between, with times in milliseconds from the start of the sound:
//   language  de
//   text      1200  3400  What was said.
//   done      30000
#include <ggml-backend.h>
#include <whisper.h>

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <string>
#include <thread>
#include <utility>
#include <vector>

#include <fcntl.h>
#include <io.h>

// The network that finds speech, put in by build-speech.sh.
extern const unsigned char vad_model[];
extern const unsigned int vad_model_len;

namespace {
using Spans = std::vector<std::pair<size_t, size_t>>;

constexpr size_t SECOND = WHISPER_SAMPLE_RATE;
// Whisper always computes as much as for 30 seconds, so that much goes into each step where possible.
constexpr size_t WINDOW = 30 * SECOND;

[[noreturn]] void fail(const char * message) {
    std::fprintf(stderr, "%s\n", message);
    std::exit(1);
}

long long milliseconds(size_t samples) {
    return static_cast<long long>(samples) * 1000 / WHISPER_SAMPLE_RATE;
}

// Which graphics card to take. Without this, a laptop would often use its slow one, which shows the video as well.
int graphics_card() {
    int integrated = 0;
    for (size_t i = 0; i < ggml_backend_dev_count(); ++i) {
        const auto type = ggml_backend_dev_type(ggml_backend_dev_get(i));
        if (type == GGML_BACKEND_DEVICE_TYPE_GPU) return integrated;
        if (type == GGML_BACKEND_DEVICE_TYPE_IGPU) ++integrated;
    }
    return 0;
}

whisper_vad_context * load_vad() {
    struct Reader { size_t at = 0; } reader;
    whisper_model_loader loader = {};
    loader.context = &reader;
    loader.read = [](void * context, void * output, size_t size) {
        auto & at = static_cast<Reader *>(context)->at;
        size = std::min(size, vad_model_len - at);
        std::memcpy(output, vad_model + at, size);
        at += size;
        return size;
    };
    loader.eof = [](void * context) { return static_cast<Reader *>(context)->at >= vad_model_len; };
    loader.close = [](void *) {};
    auto params = whisper_vad_default_context_params();
    // It computes one tiny step after the other. More threads only wait for each other there, and take ten times as long.
    params.n_threads = 1;
    params.use_gpu = false;
    return whisper_vad_init_with_params(&loader, params);
}

// Where somebody speaks, with a little room around it.
Spans find_speech(whisper_vad_context * vad, const std::vector<float> & sound) {
    auto params = whisper_vad_default_params();
    params.speech_pad_ms = 150;
    auto * found = whisper_vad_segments_from_samples(vad, params, sound.data(), static_cast<int>(sound.size()));
    if (!found) fail("Looking for speech failed");
    Spans spans;
    for (int i = 0; i < whisper_vad_segments_n_segments(found); ++i) {
        // Hundredths of a second.
        const auto sample = [&](float time) { return std::min(static_cast<size_t>(std::max(time, 0.f) * SECOND / 100), sound.size()); };
        spans.emplace_back(sample(whisper_vad_segments_get_segment_t0(found, i)), sample(whisper_vad_segments_get_segment_t1(found, i)));
    }
    whisper_vad_free_segments(found);
    return spans;
}

// The number of spans to take into this step, so that it ends in a pause: the longest one late in the window, else the last one.
size_t cut(const Spans & spans) {
    size_t best = 0, longest = 0;
    for (size_t i = 1; i < spans.size(); ++i) {
        const size_t pause = spans[i].first - spans[i - 1].second;
        if (spans[i - 1].second < 20 * SECOND) {
            if (spans[i - 1].second >= 5 * SECOND) best = i;
        } else if (pause > longest) {
            longest = pause;
            best = i;
        }
    }
    return best;
}
} // namespace

int main(int argc, char ** argv) {
    if (argc != 4) fail("speech <model> <language> <transcribe|translate>");
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);

    // The rest is for the video. On a graphics card the processor has little to do.
    const int threads = std::max(1u, std::thread::hardware_concurrency() / 2);
    std::string language = argv[2];
    bool certain = language != "auto";
    if (certain && whisper_lang_id(language.c_str()) < 0) fail("Unknown language");

    auto context_params = whisper_context_default_params();
    context_params.gpu_device = graphics_card();
    auto * whisper = whisper_init_from_file_with_params(argv[1], context_params);
    if (!whisper) fail("Could not load the model");
    auto * vad = load_vad();
    if (!vad) fail("Could not load the network that finds speech");

    std::vector<float> sound;
    size_t before = 0; // how much came before `sound`
    bool ended = false;
    const auto drop = [&](size_t samples) {
        sound.erase(sound.begin(), sound.begin() + static_cast<std::ptrdiff_t>(samples));
        before += samples;
        std::printf("done\t%lld\n", milliseconds(before));
        std::fflush(stdout);
    };

    while (true) {
        if (!ended && sound.size() < WINDOW) {
            const size_t had = sound.size();
            sound.resize(WINDOW);
            const size_t got = std::fread(sound.data() + had, sizeof(float), WINDOW - had, stdin);
            sound.resize(had + got);
            ended = sound.size() < WINDOW;
        }
        if (sound.empty()) break;

        const auto spans = find_speech(vad, sound);
        if (spans.empty()) {
            // Somebody may have just begun.
            drop(ended ? sound.size() : sound.size() - SECOND / 2);
            continue;
        }
        if (!ended && spans.front().first > SECOND) {
            drop(spans.front().first);
            continue;
        }

        // Everything up to the end of the sound, or up to a pause where the next step begins.
        const size_t taken = ended ? 0 : cut(spans);
        const size_t end = taken ? spans[taken - 1].second : ended ? spans.back().second : sound.size();
        size_t next = taken ? spans[taken].first : sound.size();
        const int length = static_cast<int>(end);

        if (!certain) {
            std::vector<float> chances(static_cast<size_t>(whisper_lang_max_id()) + 1);
            if (whisper_pcm_to_mel(whisper, sound.data(), length, threads) != 0) fail("Reading the sound failed");
            const int id = whisper_lang_auto_detect(whisper, 0, threads, chances.data());
            if (id < 0) fail("Recognising the language failed");
            certain = chances[static_cast<size_t>(id)] > 0.9f;
            if (language != whisper_lang_str(id)) {
                language = whisper_lang_str(id);
                std::printf("language\t%s\n", language.c_str());
            }
        }

        auto params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
        params.n_threads = threads;
        params.language = language.c_str();
        params.translate = std::strcmp(argv[3], "translate") == 0;
        params.no_context = true;
        params.suppress_nst = true;
        params.print_progress = false;
        params.print_timestamps = false;
        if (whisper_full(whisper, params, sound.data(), length) != 0) fail("Recognising speech failed");

        int count = whisper_full_n_segments(whisper);
        if (!taken && !ended && count > 1) {
            // There was no pause, so the last sentence is cut off. It comes again in the next step.
            const size_t last = static_cast<size_t>(std::max<int64_t>(whisper_full_get_segment_t0(whisper, count - 1), 0)) * SECOND / 100;
            if (last > 10 * SECOND && last < next) {
                next = last;
                --count;
            }
        }
        size_t heard = 0;
        for (int i = 0; i < count; ++i) {
            size_t from = static_cast<size_t>(std::max<int64_t>(whisper_full_get_segment_t0(whisper, i), 0)) * SECOND / 100;
            size_t to = static_cast<size_t>(std::max<int64_t>(whisper_full_get_segment_t1(whisper, i), 0)) * SECOND / 100;
            // Whisper's times are rough, so they get trimmed to the speech. Where nobody speaks, it makes things up.
            const auto first = std::find_if(spans.begin(), spans.end(), [&](const auto & span) { return span.second > from; });
            const auto after = std::find_if(first, spans.end(), [&](const auto & span) { return span.first >= to; });
            if (first == after) continue;
            from = std::max(from, first->first);
            to = std::min(to, (after - 1)->second);
            heard = to;
            std::string text = whisper_full_get_segment_text(whisper, i);
            std::replace_if(text.begin(), text.end(), [](unsigned char c) { return c < ' '; }, ' ');
            std::printf("text\t%lld\t%lld\t%s\n", milliseconds(before + from), milliseconds(before + to), text.c_str());
        }
        // Behind a pause Whisper often stops too early. Then the next step begins with what it has left out.
        const auto missed = std::find_if(spans.begin(), spans.end(), [&](const auto & span) {
            return span.first >= heard && span.second - span.first > SECOND / 2;
        });
        if (heard > 0 && missed != spans.end()) next = std::min(next, missed->first);
        drop(next);
    }
    // Freeing everything takes time, and Windows does it anyway.
    std::fflush(stdout);
    std::_Exit(0);
}
